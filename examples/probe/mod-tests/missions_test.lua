-- Checks of the missions' contents, run by run.lua.

local function shell_quote(s)
	return "'" .. s:gsub("'", "'\\''") .. "'"
end

-- Runs a Lua file that sets one global, as the mission editor writes them, and
-- returns that global.
local function load_global(path, name)
	local chunk = assert(loadfile(path))
	local env = {}
	setfenv(chunk, env)
	chunk()
	return assert(env[name], path .. " sets no " .. name)
end

local function mission_src(n)
	return MOD_DIR .. "/Missions/src/" .. n
end

-- The one helicopter unit of a mission.
local function only_unit(mission)
	local units = {}
	for _, side in pairs(mission.coalition) do
		for _, country in pairs(side.country or {}) do
			for _, group in pairs((country.helicopter or {}).group or {}) do
				for _, u in pairs(group.units or {}) do
					units[#units + 1] = u
				end
			end
		end
	end
	assert(#units == 1, #units .. " helicopter units")
	return units[1]
end

-- The script text of each a_do_script action in a mission's start triggers. The
-- mission editor keeps the text in l10n/DEFAULT/dictionary under the key the
-- action names, and calls a_do_script(getValueDictByKey(key)) (read from pydcs,
-- an open-source mission writer [unverified]).
local function start_scripts(mission, dictionary)
	local scripts = {}
	for i, rule in pairs(mission.trigrules) do
		if rule.predicate == "triggerStart" then
			assert(mission.trig.funcStartup[i], "start trigger " .. i .. " has no funcStartup entry")
			assert(mission.trig.func[i] == nil, "start trigger " .. i .. " also runs each check")
			for _, a in pairs(rule.actions) do
				if a.predicate == "a_do_script" then
					local text = assert(dictionary[a.text], "no dictionary entry " .. tostring(a.text))
					assert(a.KeyDict_text == a.text, "KeyDict_text differs from text")
					local call = "a_do_script(getValueDictByKey(\"" .. a.text .. "\"));"
					assert(mission.trig.actions[i]:find(call, 1, true), "trig.actions[" .. i .. "] does not call " .. call)
					scripts[#scripts + 1] = text
				end
			end
		end
	end
	return scripts
end

local DETACH_FIXED = "probe-hot-detach-fixed"

test(DETACH_FIXED .. " flies efm-probe-fixed-detach", function()
	local m = load_global(mission_src(DETACH_FIXED) .. "/mission", "mission")
	assert(only_unit(m).type == "efm-probe-fixed-detach", "type " .. tostring(only_unit(m).type))
end)

test(DETACH_FIXED .. " has probe-hot-detach's five blast triggers", function()
	local m = load_global(mission_src(DETACH_FIXED) .. "/mission", "mission")
	local d = load_global(mission_src("probe-hot-detach") .. "/mission", "mission")
	local want = {2, 5, 10, 20, 50} -- probe-hot-detach's volumes, test values
	local blasts = 0
	for i, rule in pairs(m.trigrules) do
		local a = rule.actions[1]
		if a.predicate == "a_explosion" then
			blasts = blasts + 1
			local o = d.trigrules[i]
			assert(o and o.actions[1].predicate == "a_explosion", "blast " .. i .. " is not in probe-hot-detach")
			assert(rule.predicate == "triggerOnce" and rule.rules[1].seconds == o.rules[1].seconds, "blast " .. i .. " time differs")
			for _, k in ipairs({"zone", "altitude", "volume"}) do
				assert(a[k] == o.actions[1][k], "blast " .. i .. " " .. k .. " differs")
			end
			assert(a.volume == want[i], "blast " .. i .. " volume " .. tostring(a.volume))
			assert(m.trig.actions[i] == d.trig.actions[i] and m.trig.conditions[i] == d.trig.conditions[i], "blast " .. i .. " trig text differs")
		end
	end
	assert(blasts == 5, blasts .. " blasts")
	local z, dz = m.triggers.zones[1], d.triggers.zones[1]
	assert(z.x == dz.x and z.y == dz.y, "zone moved")
	assert(z.radius == dz.radius, "zone radius " .. tostring(z.radius))
end)

test(DETACH_FIXED .. " has a start script that logs getDrawArgumentValue(81) and life", function()
	local dir = mission_src(DETACH_FIXED)
	local m = load_global(dir .. "/mission", "mission")
	local scripts = start_scripts(m, load_global(dir .. "/l10n/DEFAULT/dictionary", "dictionary"))
	assert(#scripts == 1, #scripts .. " start scripts")
	local s = scripts[1]
	assert(s:find("getDrawArgumentValue(81)", 1, true), "script does not name getDrawArgumentValue(81)")
	assert(s:find("getLife()", 1, true), "script does not name getLife()")
	assert(s:find("Unit.getByName(\"" .. only_unit(m).name .. "\")", 1, true), "script does not look up the probe unit by its name")
end)

-- Runs the start script with stubs of the DCS mission scripting calls it makes,
-- while the unit exists and after it is gone, and checks the lines it logs.
test(DETACH_FIXED .. "'s start script logs each second, with and without the unit", function()
	local dir = mission_src(DETACH_FIXED)
	local m = load_global(dir .. "/mission", "mission")
	local s = start_scripts(m, load_global(dir .. "/l10n/DEFAULT/dictionary", "dictionary"))[1]
	local chunk = assert(loadstring(s, DETACH_FIXED .. " start script"))
	-- clock is what timer.getTime() returns: a time apart from the scheduler's
	-- argument, so the lines show which one the script logs.
	local logs, scheduled, found, clock = {}, nil, true, 0.5
	local unit = {
		isExist = function() return true end,
		getDrawArgumentValue = function(_, n) assert(n == 81, "arg " .. tostring(n)) return 0.25 end,
		getLife = function() return 100 end,
	}
	setfenv(chunk, {
		string = string,
		tostring = tostring,
		env = {info = function(l) logs[#logs + 1] = l end},
		timer = {
			getTime = function() return clock end,
			scheduleFunction = function(fn, a, t) scheduled = {fn = fn, arg = a, t = t} end,
		},
		Unit = {getByName = function(n) return found and n == only_unit(m).name and unit or nil end},
	})
	chunk()
	assert(scheduled and scheduled.t == 1.5, "the script does not schedule itself 1 s ahead")
	clock = 1.625
	local t = scheduled.fn(scheduled.arg, scheduled.t)
	assert(t == 2.5, "next call at " .. tostring(t))
	unit.isExist = function() return false end
	clock = 2.75
	assert(scheduled.fn(scheduled.arg, t) == 3.5, "the schedule continues when the unit no longer exists")
	found = false
	clock = 3.875
	assert(scheduled.fn(scheduled.arg, 3.5) == 4.5, "the schedule continues when the unit is not found")
	assert(logs[1] == "EFMPROBE TAIL t=1.625 arg81=0.25 life=100", "line " .. tostring(logs[1]))
	assert(logs[2] == "EFMPROBE TAIL t=2.750 unit=none", "line without the unit: " .. tostring(logs[2]))
	assert(logs[3] == "EFMPROBE TAIL t=3.875 unit=none", "line with no unit found: " .. tostring(logs[3]))
end)

-- Checks that a mission's .miz holds the dictionary of its src folder.
local function assert_miz_dictionary(n)
	local p = assert(io.popen("unzip -p " .. shell_quote(MOD_DIR .. "/Missions/" .. n .. ".miz") .. " l10n/DEFAULT/dictionary"))
	local packed = p:read("*a")
	p:close()
	local f = assert(io.open(mission_src(n) .. "/l10n/DEFAULT/dictionary", "rb"))
	local src = f:read("*a")
	f:close()
	assert(packed == src, n .. ".miz's dictionary differs from src")
end

test(DETACH_FIXED .. ".miz holds the src dictionary", function()
	assert_miz_dictionary(DETACH_FIXED)
end)

test("probe-hot-detach stays on efm-probe-detach with no start script", function()
	local m = load_global(mission_src("probe-hot-detach") .. "/mission", "mission")
	assert(only_unit(m).type == "efm-probe-detach", "type " .. tostring(only_unit(m).type))
	assert(next(m.trig.funcStartup) == nil, "probe-hot-detach has a start trigger")
end)

local CONTACT_FIXED = "probe-hot-contact-fixed"

test(CONTACT_FIXED .. " flies efm-probe-fixed with 150 kg of fuel", function()
	local u = only_unit(load_global(mission_src(CONTACT_FIXED) .. "/mission", "mission"))
	assert(u.type == "efm-probe-fixed", "type " .. tostring(u.type))
	-- 150 kg, a test value, arms the probe's contact profile, as in probe-hot-contact.
	assert(u.payload.fuel == 150, "fuel " .. tostring(u.payload.fuel))
end)

test(CONTACT_FIXED .. " has a start script that logs inAir and height", function()
	local dir = mission_src(CONTACT_FIXED)
	local m = load_global(dir .. "/mission", "mission")
	local scripts = start_scripts(m, load_global(dir .. "/l10n/DEFAULT/dictionary", "dictionary"))
	assert(#scripts == 1, #scripts .. " start scripts")
	local s = scripts[1]
	assert(s:find(":inAir()", 1, true), "script does not name inAir")
	assert(s:find("land.getHeight(", 1, true), "script does not name land.getHeight")
	assert(s:find("Unit.getByName(\"" .. only_unit(m).name .. "\")", 1, true), "script does not look up the probe unit by its name")
end)

-- Runs the start script with stubs of the DCS mission scripting calls it makes,
-- while the unit exists and after it is gone, and checks the lines it logs.
test(CONTACT_FIXED .. "'s start script logs each frame, with and without the unit", function()
	local dir = mission_src(CONTACT_FIXED)
	local m = load_global(dir .. "/mission", "mission")
	local s = start_scripts(m, load_global(dir .. "/l10n/DEFAULT/dictionary", "dictionary"))[1]
	local chunk = assert(loadstring(s, CONTACT_FIXED .. " start script"))
	-- clock is what timer.getTime() returns: a time apart from the scheduler's
	-- argument, so the lines and next times show which one the script uses.
	local logs, scheduled, found, clock = {}, nil, true, 0.5
	local unit = {
		isExist = function() return true end,
		inAir = function() return false end,
		getPoint = function() return {x = 100, y = 12.5, z = -200} end,
	}
	setfenv(chunk, {
		string = string,
		tostring = tostring,
		env = {info = function(l) logs[#logs + 1] = l end},
		land = {
			getHeight = function(p)
				assert(p.x == 100 and p.y == -200 and p.z == nil, "land.getHeight takes x and z as x and y")
				return 10.25
			end,
		},
		timer = {
			getTime = function() return clock end,
			scheduleFunction = function(fn, a, t) scheduled = {fn = fn, arg = a, t = t} end,
		},
		Unit = {getByName = function(n) return found and n == only_unit(m).name and unit or nil end},
	})
	chunk()
	assert(scheduled and scheduled.t == clock + 0.001, "the script does not schedule itself 1 ms ahead")
	clock = 1.625
	local t = scheduled.fn(scheduled.arg, 9)
	assert(t == clock + 0.001, "next call at " .. tostring(t))
	unit.inAir = function() return true end
	clock = 1.6875
	assert(scheduled.fn(scheduled.arg, 9) == clock + 0.001, "the schedule does not follow the clock")
	unit.isExist = function() return false end
	clock = 2.75
	assert(scheduled.fn(scheduled.arg, 9) == clock + 0.001, "the schedule continues when the unit no longer exists")
	found = false
	clock = 3.875
	assert(scheduled.fn(scheduled.arg, 9) == clock + 0.001, "the schedule continues when the unit is not found")
	assert(logs[1] == "EFMPROBE AIR t=1.625 air=false agl=2.2500", "line " .. tostring(logs[1]))
	assert(logs[2] == "EFMPROBE AIR t=1.688 air=true agl=2.2500", "line in the air: " .. tostring(logs[2]))
	assert(logs[3] == "EFMPROBE AIR t=2.750 unit=none", "line without the unit: " .. tostring(logs[3]))
	assert(logs[4] == "EFMPROBE AIR t=3.875 unit=none", "line with no unit found: " .. tostring(logs[4]))
end)

test(CONTACT_FIXED .. ".miz holds the src dictionary", function()
	assert_miz_dictionary(CONTACT_FIXED)
end)

test("probe-hot-contact stays on efm-probe with no start script", function()
	local m = load_global(mission_src("probe-hot-contact") .. "/mission", "mission")
	assert(only_unit(m).type == "efm-probe", "type " .. tostring(only_unit(m).type))
	assert(next(m.trig.funcStartup) == nil, "probe-hot-contact has a start trigger")
end)

local REFUEL_HALF = "probe-cold-refuel-half"

-- The value of REFUEL_HALF_FUEL_KG in the probe's lib.rs, read from the source,
-- so the mission's fuel cannot drift from the constant that arms the half-report
-- mode.
local function refuel_half_fuel_kg()
	local f = assert(io.open(MOD_DIR .. "/../src/lib.rs", "rb"))
	local src = f:read("*a")
	f:close()
	local v = src:match("pub const REFUEL_HALF_FUEL_KG: f64 = ([%d%.]+);")
	return assert(tonumber(v), "lib.rs defines no REFUEL_HALF_FUEL_KG")
end

-- The warehouse entry of an airdrome.
local function airdrome_warehouse(n, id)
	local w = load_global(mission_src(n) .. "/warehouses", "warehouses")
	return assert(w.airports[id], n .. " has no warehouse for airdrome " .. tostring(id))
end

test(REFUEL_HALF .. " flies efm-probe-fixed with REFUEL_HALF_FUEL_KG of fuel", function()
	local u = only_unit(load_global(mission_src(REFUEL_HALF) .. "/mission", "mission"))
	assert(u.type == "efm-probe-fixed", "type " .. tostring(u.type))
	local kg = refuel_half_fuel_kg()
	assert(kg == 60, "REFUEL_HALF_FUEL_KG " .. kg) -- 60 kg, a test value
	assert(u.payload.fuel == kg, "fuel " .. tostring(u.payload.fuel))
end)

test(REFUEL_HALF .. " starts cold on probe-cold-refuel's parking spot", function()
	local m = load_global(mission_src(REFUEL_HALF) .. "/mission", "mission")
	local c = load_global(mission_src("probe-cold-refuel") .. "/mission", "mission")
	local u, cu = only_unit(m), only_unit(c)
	for _, k in ipairs({"parking", "parking_id", "x", "y", "heading"}) do
		assert(u[k] == cu[k], "unit " .. k .. " " .. tostring(u[k]))
	end
	local g = m.coalition.blue.country[1].helicopter.group[1]
	local cg = c.coalition.blue.country[1].helicopter.group[1]
	local p, cp = g.route.points[1], cg.route.points[1]
	assert(p.type == "TakeOffParking", "point type " .. tostring(p.type))
	for _, k in ipairs({"type", "action", "airdromeId", "x", "y"}) do
		assert(p[k] == cp[k], "point " .. k .. " " .. tostring(p[k]))
	end
	assert(m.theatre == c.theatre, "theatre " .. tostring(m.theatre))
	local w, cw = airdrome_warehouse(REFUEL_HALF, p.airdromeId), airdrome_warehouse("probe-cold-refuel", cp.airdromeId)
	assert(w.coalition == cw.coalition, "warehouse coalition " .. tostring(w.coalition))
end)

test(REFUEL_HALF .. " has no trigger", function()
	local m = load_global(mission_src(REFUEL_HALF) .. "/mission", "mission")
	assert(next(m.trigrules) == nil and next(m.trig.funcStartup) == nil and next(m.trig.func) == nil, REFUEL_HALF .. " has a trigger")
end)

test(REFUEL_HALF .. ".miz holds the src dictionary", function()
	assert_miz_dictionary(REFUEL_HALF)
end)

test("probe-cold-refuel stays on efm-probe with 50 kg of fuel", function()
	local u = only_unit(load_global(mission_src("probe-cold-refuel") .. "/mission", "mission"))
	assert(u.type == "efm-probe", "type " .. tostring(u.type))
	assert(u.payload.fuel == 50, "fuel " .. tostring(u.payload.fuel))
end)
