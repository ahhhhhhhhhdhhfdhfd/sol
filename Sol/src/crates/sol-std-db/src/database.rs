use std::{cell::RefCell, rc::Rc};

use mlua::prelude::*;
use rusqlite::{Connection, types::Value as SqlValue};

use crate::{
    convert::{closed_error, collect_params, row_to_table, sqlite_error},
    statement::Statement,
};

/**
    A handle to an open SQLite connection.

    The connection lives behind a shared [`Rc<RefCell<_>>`] so that
    `Statement` handles can outlive the call that created them without
    borrowing the connection for their whole lifetime. Every clone of a
    `Database` refers to the same underlying connection, and closing any
    one of them closes all of them.
*/
#[derive(Clone)]
pub struct Database {
    pub(crate) connection: Rc<RefCell<Option<Connection>>>,
}

impl Database {
    /**
        Opens a SQLite database at the given path, creating the file if it
        does not exist. `:memory:` opens a private in-memory database.
    */
    pub fn open(path: &str) -> LuaResult<Self> {
        let connection = Connection::open(path).map_err(sqlite_error)?;
        Ok(Self {
            connection: Rc::new(RefCell::new(Some(connection))),
        })
    }
}

impl LuaUserData for Database {
    fn add_methods<M: LuaUserDataMethods<Self>>(methods: &mut M) {
        methods.add_method(
            "execute",
            |_, this, (sql, params): (String, Option<LuaValue>)| {
                let values = collect_params(params)?;
                let connection = this.connection.borrow();
                let connection = connection.as_ref().ok_or_else(closed_error)?;
                connection
                    .execute(&sql, rusqlite::params_from_iter(values.iter()))
                    .map_err(sqlite_error)
            },
        );

        methods.add_method(
            "query",
            |lua, this, (sql, params): (String, Option<LuaValue>)| {
                let values = collect_params(params)?;
                let connection = this.connection.borrow();
                let connection = connection.as_ref().ok_or_else(closed_error)?;
                let mut statement = connection.prepare(&sql).map_err(sqlite_error)?;
                let columns = statement
                    .column_names()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>();
                let mut rows = statement
                    .query(rusqlite::params_from_iter(values.iter()))
                    .map_err(sqlite_error)?;
                let mut result = Vec::new();
                while let Some(row) = rows.next().map_err(sqlite_error)? {
                    let mut values = Vec::with_capacity(columns.len());
                    for index in 0..columns.len() {
                        values.push(row.get::<usize, SqlValue>(index).map_err(sqlite_error)?);
                    }
                    result.push(row_to_table(lua, &columns, values)?);
                }
                Ok(result)
            },
        );

        methods.add_method("prepare", |_, this, sql: String| {
            {
                let connection = this.connection.borrow();
                let connection = connection.as_ref().ok_or_else(closed_error)?;
                // Prepare once here so syntax errors surface at :prepare
                // time; the Statement re-prepares whenever it executes,
                // since it cannot hold a borrow of the connection.
                connection.prepare(&sql).map_err(sqlite_error)?;
            }
            Ok(Statement::new(this.clone(), sql))
        });

        methods.add_method("lastInsertRowId", |_, this, ()| {
            let connection = this.connection.borrow();
            let connection = connection.as_ref().ok_or_else(closed_error)?;
            Ok(connection.last_insert_rowid())
        });

        methods.add_method("close", |_, this, ()| {
            let connection = this.connection.borrow_mut().take();
            if let Some(connection) = connection {
                connection
                    .close()
                    .map_err(|(_, error)| sqlite_error(error))?;
            }
            Ok(())
        });

        methods.add_method("transaction", |lua, this, callback: LuaFunction| {
            begin(this)?;
            let outcome = (|| -> LuaResult<LuaMultiValue> {
                let database = lua.create_userdata(this.clone())?;
                callback.call::<LuaMultiValue>(database)
            })();
            match outcome {
                Ok(values) => match commit(this) {
                    Ok(()) => Ok(values),
                    Err(error) => {
                        rollback(this);
                        Err(error)
                    }
                },
                Err(error) => {
                    rollback(this);
                    Err(error)
                }
            }
        });

        methods.add_meta_method(LuaMetaMethod::ToString, |_, _, ()| Ok("Database"));
    }

    fn add_fields<F: LuaUserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field(LuaMetaMethod::Type, "Database");
    }
}

fn begin(database: &Database) -> LuaResult<()> {
    let connection = database.connection.borrow();
    let connection = connection.as_ref().ok_or_else(closed_error)?;
    connection.execute_batch("BEGIN").map_err(sqlite_error)
}

fn commit(database: &Database) -> LuaResult<()> {
    let connection = database.connection.borrow();
    let connection = connection.as_ref().ok_or_else(closed_error)?;
    connection.execute_batch("COMMIT").map_err(sqlite_error)
}

fn rollback(database: &Database) {
    if let Ok(connection) = database.connection.try_borrow() {
        if let Some(connection) = connection.as_ref() {
            let _ = connection.execute_batch("ROLLBACK");
        }
    }
}
