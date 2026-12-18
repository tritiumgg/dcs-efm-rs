-- Offline checks of the probe mod's Lua, run by Lua 5.1 (DCS's Lua version):
--   lua examples/probe/mod-tests/run.lua <mod dir> <tests dir>
-- It loads probe_vehicle.lua with stubs for the DCS globals it calls, runs each
-- *_test.lua in the tests dir, and checks the missions: every helicopter or plane
-- unit in Missions/src/*/mission flies a type in PROBE_VARIANTS, and each .miz holds
-- the mission file of its src folder. Needs a POSIX shell, find and unzip.

local mod_dir = assert(arg[1], "usage: run.lua <mod dir> <tests dir>")
local tests_dir = assert(arg[2], "usage: run.lua <mod dir> <tests dir>")

local failures = 0
local passes = 0

local function fail(name, msg)
	failures = failures + 1
	io.stderr:write("FAIL " .. name .. ": " .. tostring(msg) .. "\n")
end

local function run(name, fn)
	local ok, err = pcall(fn)
	if ok then
		passes = passes + 1
		print("ok   " .. name)
	else
		fail(name, err)
	end
end

local function read_file(path)
	local f = io.open(path, "rb")
	if not f then
		return nil
	end
	local s = f:read("*a")
	f:close()
	return s
end

local function lines_of(cmd)
	local p = assert(io.popen(cmd))
	local out = {}
	for l in p:lines() do
		out[#out + 1] = l
	end
	p:close()
	table.sort(out)
	return out
end

local function shell_quote(s)
	return "'" .. s:gsub("'", "'\\''") .. "'"
end

-- An environment that holds `globals` and the standard library, and fails on a
-- read of any other global, so a DCS global that run.lua does not stub is caught.
local function strict_env(globals)
	return setmetatable(globals, {
		__index = function(_, k)
			local v = _G[k]
			if v == nil then
				error("read of undefined global " .. tostring(k), 2)
			end
			return v
		end,
	})
end

-- Loads probe_vehicle.lua with stubs of the DCS globals it calls. The stubs return
-- plain markers; only add_aircraft records what it gets.
local function load_vehicle()
	local added = {}
	local env = strict_env({
		_ = function(s) return s end,
		add_aircraft = function(t) added[#added + 1] = t end,
		aircraft_task = function(t) return {task = t} end,
		makeHelicopterCanopyGeometry = function(...) return {canopy = {...}} end,
		LOOK_AVERAGE = "LOOK_AVERAGE",
		MODULATION_AM = 0,
		Transport = "Transport",
		WSTYPE_PLACEHOLDER = "WSTYPE_PLACEHOLDER",
		wsType_Air = "wsType_Air",
		wsType_Helicopter = "wsType_Helicopter",
		wsType_Battleplane = "wsType_Battleplane",
	})
	local chunk = assert(loadfile(mod_dir .. "/probe_vehicle.lua"))
	setfenv(chunk, env)
	chunk()
	return rawget(env, "PROBE_VARIANTS"), added
end

local variants, added
run("load probe_vehicle.lua", function()
	variants, added = load_vehicle()
	assert(type(variants) == "table" and #variants > 0, "PROBE_VARIANTS is empty")
	assert(#added == #variants, "add_aircraft ran " .. #added .. " times for " .. #variants .. " variants")
end)
if not variants then
	io.stderr:write("probe-lua-test: probe_vehicle.lua did not load\n")
	os.exit(1)
end

local names = {}
for _, v in ipairs(variants) do
	names[v.name] = v
end

-- Each test file sees `test(name, fn)`, `variant(name)`, PROBE_VARIANTS, ADDED
-- (the tables passed to add_aircraft) and MOD_DIR.
local test_files = lines_of("find " .. shell_quote(tests_dir) .. " -name '*_test.lua'")
if #test_files == 0 then
	fail("test files", "no *_test.lua in " .. tests_dir)
end
for _, path in ipairs(test_files) do
	local chunk, err = loadfile(path)
	if not chunk then
		fail(path, err)
	else
		local env = strict_env({
			test = function(name, fn) run(path:match("[^/]*$") .. ": " .. name, fn) end,
			variant = function(name) return names[name] end,
			PROBE_VARIANTS = variants,
			ADDED = added,
			MOD_DIR = mod_dir,
		})
		setfenv(chunk, env)
		local ok, e = pcall(chunk)
		if not ok then
			fail(path, e)
		end
	end
end

-- Mission checks.
local missions = mod_dir .. "/Missions"
local srcs = lines_of("find " .. shell_quote(missions .. "/src") .. " -mindepth 1 -maxdepth 1 -type d")
local mizs = lines_of("find " .. shell_quote(missions) .. " -maxdepth 1 -name '*.miz'")

run("every mission has a src folder", function()
	assert(#srcs > 0, "no folders in " .. missions .. "/src")
	for _, m in ipairs(mizs) do
		local n = m:match("([^/]*)%.miz$")
		assert(read_file(missions .. "/src/" .. n .. "/mission"), n .. ".miz has no src/" .. n .. "/mission")
	end
end)

for _, dir in ipairs(srcs) do
	local n = dir:match("[^/]*$")
	run(n .. ": units fly probe types", function()
		local chunk = assert(loadfile(dir .. "/mission"))
		local env = {}
		setfenv(chunk, env)
		chunk()
		assert(type(env.mission) == "table", "no mission table")
		local count = 0
		for _, side in pairs(env.mission.coalition or {}) do
			for _, country in pairs(side.country or {}) do
				for _, category in ipairs({"helicopter", "plane"}) do
					for _, group in pairs((country[category] or {}).group or {}) do
						for _, unit in pairs(group.units or {}) do
							assert(names[unit.type], "unit " .. tostring(unit.name) .. " flies " .. tostring(unit.type) .. ", not a PROBE_VARIANTS name")
							count = count + 1
						end
					end
				end
			end
		end
		assert(count > 0, "no helicopter or plane unit")
	end)
	run(n .. ": .miz holds src mission", function()
		local miz = missions .. "/" .. n .. ".miz"
		assert(read_file(miz), "no " .. n .. ".miz")
		local p = assert(io.popen("unzip -p " .. shell_quote(miz) .. " mission"))
		local packed = p:read("*a")
		p:close()
		assert(packed == read_file(dir .. "/mission"), n .. ".miz's mission differs from src/" .. n .. "/mission")
	end)
end

print(string.format("probe-lua-test: %d passed, %d failed", passes, failures))
if failures > 0 then
	os.exit(1)
end
