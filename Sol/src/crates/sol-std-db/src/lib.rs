#![allow(clippy::cargo_common_metadata)]

use mlua::prelude::*;

mod convert;
mod database;
mod statement;

use self::database::Database;

const TYPEDEFS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/types.d.luau"));

/// Returns a string containing type definitions for the `db` library.
#[must_use]
pub fn typedefs() -> String {
    TYPEDEFS.to_string()
}

/// Creates the `db` standard library module.
///
/// # Errors
///
/// Errors when out of memory.
pub fn module(lua: Lua) -> LuaResult<LuaTable> {
    let t = lua.create_table()?;
    t.set("version", "sol-db")?;
    t.set("open", lua.create_function(open_database)?)?;
    t.set_readonly(true);
    Ok(t)
}

fn open_database(_: &Lua, path: String) -> LuaResult<Database> {
    Database::open(&path)
}

#[cfg(test)]
mod tests {
    use super::module;
    use mlua::prelude::*;

    fn with_db_module() -> Lua {
        let lua = Lua::new();
        let module = module(lua.clone()).expect("db module should be created");
        lua.globals()
            .set("db", module)
            .expect("db global should be set");
        lua
    }

    fn run(lua: &Lua, code: &str) {
        lua.load(code).exec().expect("lua snippet should succeed");
    }

    #[test]
    fn in_memory_round_trip() {
        let lua = with_db_module();
        run(
            &lua,
            r#"
            local conn = db.open(":memory:")
            local changed = conn:execute([[
                CREATE TABLE items (
                    id INTEGER PRIMARY KEY,
                    name TEXT,
                    price REAL,
                    data BLOB,
                    active INTEGER
                )
            ]])
            assert(changed == 0, "CREATE TABLE changes: " .. tostring(changed))
            local inserted = conn:execute(
                "INSERT INTO items (name, price, data, active) VALUES (?, ?, ?, ?)",
                { "apple", 1.5, buffer.fromstring("raw"), true }
            )
            assert(inserted == 1, "insert changes: " .. tostring(inserted))
            assert(conn:lastInsertRowId() == 1, "last insert rowid")

            local rows = conn:query("SELECT * FROM items")
            assert(#rows == 1, "row count")
            local row = rows[1]
            assert(row.id == 1)
            assert(row.name == "apple")
            assert(row.price == 1.5)
            assert(type(row.data) == "buffer")
            assert(row.active == 1)

            conn:execute("INSERT INTO items (name) VALUES (NULL)")
            local null_row = conn:query("SELECT * FROM items WHERE id = 2")[1]
            assert(null_row.name == nil)

            conn:close()
            conn:close()
            "#,
        );
    }

    #[test]
    fn parameter_binding_matrix() {
        let lua = with_db_module();
        run(
            &lua,
            r#"
            local conn = db.open(":memory:")
            local stmt = conn:prepare("SELECT ? AS a, ? AS b, ? AS c, ? AS d, ? AS e, ? AS f")
            stmt:bind(nil, true, 7, 2.5, "text", buffer.fromstring("blob"))
            local row = stmt:step()
            assert(row ~= nil)
            assert(row.a == nil)
            assert(row.b == 1)
            assert(row.c == 7)
            assert(row.d == 2.5)
            assert(row.e == "text")
            assert(type(row.f) == "buffer")
            assert(stmt:step() == nil)
            "#,
        );
    }

    #[test]
    fn prepared_statement_lifecycle() {
        let lua = with_db_module();
        run(
            &lua,
            r#"
            local conn = db.open(":memory:")
            conn:execute("CREATE TABLE t (value INTEGER)")
            conn:execute("INSERT INTO t VALUES (1), (2), (3)")

            local stmt = conn:prepare("SELECT value FROM t WHERE value >= ? ORDER BY value")
            stmt:bind(2)
            local first = stmt:step()
            assert(first ~= nil and first.value == 2)
            local rest = stmt:rows()
            assert(#rest == 1 and rest[1].value == 3)
            assert(stmt:step() == nil)

            stmt:reset()
            assert(stmt:step() ~= nil)

            stmt:finalize()
            stmt:finalize()
            assert(not pcall(function()
                return stmt:step()
            end))
            "#,
        );
    }

    #[test]
    fn transaction_commits_and_rolls_back() {
        let lua = with_db_module();
        run(
            &lua,
            r#"
            local conn = db.open(":memory:")
            conn:execute("CREATE TABLE t (value INTEGER)")

            local result = conn:transaction(function(c)
                c:execute("INSERT INTO t VALUES (10)")
                return "committed"
            end)
            assert(result == "committed")
            assert(#conn:query("SELECT * FROM t") == 1)

            local ok = pcall(function()
                conn:transaction(function(c)
                    c:execute("INSERT INTO t VALUES (20)")
                    error("rollback please")
                end)
            end)
            assert(ok == false)
            assert(#conn:query("SELECT * FROM t") == 1)
            "#,
        );
    }

    #[test]
    fn errors_carry_sqlite_messages() {
        let lua = with_db_module();
        run(
            &lua,
            r#"
            local conn = db.open(":memory:")
            local ok, err = pcall(function()
                return conn:query("SELECT * FROM missing_table")
            end)
            assert(not ok)
            assert(
                tostring(err):find("no such table", 1, true) ~= nil,
                tostring(err)
            )
            "#,
        );
    }
}
