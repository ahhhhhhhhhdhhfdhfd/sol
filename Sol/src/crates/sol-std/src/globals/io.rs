use mlua::prelude::*;

/**
    Lua source implementing a small `io` compatibility library on top of
    the `fs` module.

    Luau has no `io` library at all (neither the VM nor Roblox provides
    one), so this is a Sol extension for guests that expect the classic
    Lua file API: `io.open`, `io.lines`, `io.type`, `io.write`,
    `file:read`, `file:write`, `file:lines`, `file:seek`, `file:flush`,
    `file:close`.

    The chunk takes the `fs` module table as its single argument and
    returns the `io` table. Files are buffered whole (Sol's fs is
    whole-file), and `"a"` append mode re-reads then rewrites on close.
*/
pub const IO_SHIM_LUA: &str = r##"
local fs = ...
local io = {}

local function open(path, mode)
    mode = mode or "r"
    if type(path) ~= "string" then
        error("invalid argument #1 to 'open' (string expected, got " .. type(path) .. ")", 3)
    end
    -- One stat decides both the existence check and the eager read below;
    -- a freshly created file is known to exist without another stat.
    local created = false
    if mode:find("w") then
        fs.writeFile(path, "")
        created = true
    elseif mode:find("a") and not fs.isFile(path) then
        fs.writeFile(path, "")
        created = true
    elseif mode:find("r") and not fs.isFile(path) then
        error(path .. ": No such file or directory", 3)
    end
    local handle = {
        path = path,
        mode = mode,
        closed = false,
        out = {},
        pos = 1,
    }
    handle.data = (created or fs.isFile(path)) and fs.readFile(path) or ""
    if mode:find("a") then
        handle.pos = #handle.data + 1
    elseif mode:find("w") then
        handle.data = ""
        handle.pos = 1
    end

    function handle:read(fmt)
        fmt = fmt or "l"
        if self.closed then error("attempt to use a closed file", 2) end
        if fmt == "a" or fmt == "*a" then
            -- Whole buffer: strings are immutable, so hand out `data`
            -- itself when reading from the start instead of copying it
            -- with `sub`.
            local data = self.data
            local pos = self.pos
            self.pos = #data + 1
            if pos == 1 then return data end
            return data:sub(pos)
        elseif fmt == "l" or fmt == "*l" then
            if self.pos > #self.data then return nil end
            local nl = self.data:find("\n", self.pos, true)
            local line
            if nl then
                line = self.data:sub(self.pos, nl - 1)
                self.pos = nl + 1
            else
                line = self.data:sub(self.pos)
                self.pos = #self.data + 1
            end
            return line
        elseif fmt == "n" or fmt == "*n" then
            local num = self.data:match("^%s*(%-?%d+%.?%d*)", self.pos)
            if num then
                self.pos = self.pos + #num
                return tonumber(num)
            end
            return nil
        elseif type(fmt) == "number" then
            if fmt <= 0 or self.pos > #self.data then return nil end
            local chunk = self.data:sub(self.pos, self.pos + fmt - 1)
            self.pos = self.pos + #chunk
            return chunk
        end
        error("bad argument #1 to 'read' (invalid format)", 2)
    end

    function handle:lines()
        return function()
            return self:read("l")
        end
    end

    function handle:write(...)
        if self.closed then error("attempt to use a closed file", 2) end
        for i = 1, select("#", ...) do
            table.insert(self.out, tostring(select(i, ...)))
        end
        return self
    end

    function handle:flush()
        if self.closed then error("attempt to use a closed file", 2) end
        if #self.out > 0 then
            self.data = self.data:sub(1, self.pos - 1) .. table.concat(self.out) .. self.data:sub(self.pos)
            self.pos = self.pos + #table.concat(self.out)
            self.out = {}
        end
        return self
    end

    function handle:seek(whence, offset)
        if self.closed then error("attempt to use a closed file", 2) end
        whence = whence or "cur"
        offset = offset or 0
        local base
        if whence == "set" then
            base = 1
        elseif whence == "cur" then
            base = self.pos
        elseif whence == "end" then
            base = #self.data + 1
        else
            error("invalid argument #1 to 'seek' (invalid option '" .. tostring(whence) .. "')", 2)
        end
        local target = math.max(1, base + offset)
        self.pos = target
        return target - 1
    end

    function handle:close()
        if self.closed then return end
        self:flush()
        self.closed = true
        if self.mode:find("w") or self.mode:find("a") then
            fs.writeFile(self.path, self.data)
        end
    end

    return handle
end

function io.open(path, mode)
    return open(path, mode)
end

function io.lines(path)
    if path == nil then
        error("invalid argument #1 to 'lines' (string expected, got nil)", 2)
    end
    local h = open(path, "r")
    return h:lines()
end

function io.type(v)
    if type(v) == "table" and v.read and v.close then
        return v.closed and "closed file" or "file"
    end
    return nil
end

io.stdin = { read = function(_, ...) return nil end }
io.stdout = { write = function(_, ...) io.write(...) end }
io.stderr = { write = function(_, ...) io.write(...) end }

function io.write(...)
    local parts = {}
    for i = 1, select("#", ...) do
        parts[#parts + 1] = tostring(select(i, ...))
    end
    print(table.concat(parts))
end

function io.flush() end

return io
"##;

/**
    Builds the `io` compatibility table, using the guest `fs` global.
*/
pub fn create(lua: &Lua, fs: LuaValue) -> LuaResult<LuaValue> {
    lua.load(IO_SHIM_LUA).call::<LuaValue>(fs)
}
