use std::{cell::RefCell, rc::Rc};

use mlua::prelude::*;
use rusqlite::types::Value as SqlValue;

use crate::{
    convert::{closed_error, lua_to_sql, row_to_table, sqlite_error},
    database::Database,
};

/**
    A prepared SQL statement, created by `Database:prepare`.

    SQLite's own `sqlite3_stmt` borrows its connection, which cannot be
    held across Lua calls in a `'static` userdata, so this handle instead
    keeps the SQL text and the bound parameters and re-prepares the
    statement whenever it executes. Results are materialized once per
    execution and then handed out row by row.
*/
#[derive(Clone)]
pub struct Statement {
    inner: Rc<RefCell<StatementInner>>,
}

struct StatementInner {
    database: Database,
    sql: String,
    bindings: Vec<SqlValue>,
    columns: Vec<String>,
    rows: Option<Vec<Vec<SqlValue>>>,
    next_row: usize,
    finalized: bool,
}

impl Statement {
    pub(crate) fn new(database: Database, sql: String) -> Self {
        Self {
            inner: Rc::new(RefCell::new(StatementInner {
                database,
                sql,
                bindings: Vec::new(),
                columns: Vec::new(),
                rows: None,
                next_row: 0,
                finalized: false,
            })),
        }
    }

    /**
        Runs the statement with the currently bound parameters, unless the
        result has already been materialized.

        # Errors

        Errors when the handle is finalized or the database is closed, and
        when preparing or stepping the statement fails.
    */
    fn materialize(&self) -> LuaResult<()> {
        let mut inner = self.inner.borrow_mut();
        if inner.finalized {
            return Err(finalized_error());
        }
        if inner.rows.is_some() {
            return Ok(());
        }
        let (columns, rows) = {
            let connection = inner.database.connection.borrow();
            let connection = connection.as_ref().ok_or_else(closed_error)?;
            let mut statement = connection.prepare(&inner.sql).map_err(sqlite_error)?;
            let columns = statement
                .column_names()
                .map(ToString::to_string)
                .collect::<Vec<_>>();
            let mut rows = statement
                .query(rusqlite::params_from_iter(inner.bindings.iter()))
                .map_err(sqlite_error)?;
            let mut collected = Vec::new();
            while let Some(row) = rows.next().map_err(sqlite_error)? {
                let mut values = Vec::with_capacity(columns.len());
                for index in 0..columns.len() {
                    values.push(row.get::<usize, SqlValue>(index).map_err(sqlite_error)?);
                }
                collected.push(values);
            }
            (columns, collected)
        };
        inner.columns = columns;
        inner.rows = Some(rows);
        inner.next_row = 0;
        Ok(())
    }
}

impl LuaUserData for Statement {
    fn add_methods<M: LuaUserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("bind", |_, this, values: LuaMultiValue| {
            let mut bindings = Vec::new();
            for value in values {
                bindings.push(lua_to_sql(value)?);
            }
            let mut inner = this.inner.borrow_mut();
            if inner.finalized {
                return Err(finalized_error());
            }
            inner.bindings = bindings;
            inner.columns.clear();
            inner.rows = None;
            inner.next_row = 0;
            Ok(())
        });

        methods.add_method("step", |lua, this, ()| {
            this.materialize()?;
            let mut inner = this.inner.borrow_mut();
            let values = {
                let rows = inner.rows.as_ref();
                match rows {
                    Some(rows) if inner.next_row < rows.len() => Some(rows[inner.next_row].clone()),
                    _ => None,
                }
            };
            let Some(values) = values else {
                return Ok(None::<LuaTable>);
            };
            let columns = inner.columns.clone();
            inner.next_row += 1;
            Ok(Some(row_to_table(lua, &columns, values)?))
        });

        methods.add_method("rows", |lua, this, ()| {
            this.materialize()?;
            let mut inner = this.inner.borrow_mut();
            let (columns, remaining) = {
                let remaining = inner
                    .rows
                    .as_ref()
                    .and_then(|rows| rows.get(inner.next_row..))
                    .map(|rows| rows.to_vec())
                    .unwrap_or_default();
                (inner.columns.clone(), remaining)
            };
            inner.next_row += remaining.len();
            let mut result = Vec::with_capacity(remaining.len());
            for values in remaining {
                result.push(row_to_table(lua, &columns, values)?);
            }
            Ok(result)
        });

        methods.add_method("reset", |_, this, ()| {
            let mut inner = this.inner.borrow_mut();
            if inner.finalized {
                return Err(finalized_error());
            }
            // Like sqlite3_reset, the bound parameters are kept.
            inner.columns.clear();
            inner.rows = None;
            inner.next_row = 0;
            Ok(())
        });

        methods.add_method("finalize", |_, this, ()| {
            let mut inner = this.inner.borrow_mut();
            inner.finalized = true;
            inner.bindings.clear();
            inner.columns.clear();
            inner.rows = None;
            inner.next_row = 0;
            Ok(())
        });

        methods.add_meta_method(LuaMetaMethod::ToString, |_, _, ()| Ok("Statement"));
    }

    fn add_fields<F: LuaUserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field(LuaMetaMethod::Type, "Statement");
    }
}

fn finalized_error() -> LuaError {
    LuaError::runtime("statement is finalized")
}
