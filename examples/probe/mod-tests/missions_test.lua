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

-- The script text of each a_do_script action in a mission's start triggers. For
-- a mission `version` of 19 or more, the action's `text` is the script source
-- itself, not a dictionary key, and trig.actions holds a_do_script(<the source as
-- a Lua string>) (MissionEditor/modules/me_trigrules.lua, read from ED's files).
local function start_scripts(mission)
	assert(mission.version >= 19, "mission version " .. tostring(mission.version))
	local scripts = {}
	for i, rule in pairs(mission.trigrules) do
		if rule.predicate == "triggerStart" then
			assert(mission.trig.funcStartup[i], "start trigger " .. i .. " has no funcStartup entry")
			assert(mission.trig.func[i] == nil, "start trigger " .. i .. " also runs each check")
			for _, a in pairs(rule.actions) do
				if a.predicate == "a_do_script" then
					local text = a.text
					assert(type(text) == "string" and not text:find("^DictKey_"), "action text is a dictionary key: " .. tostring(text))
					assert(loadstring(text), "action text does not compile")
					assert(a.KeyDict_text == nil, "action has a KeyDict_text")
					local call = "a_do_script(" .. string.format("%q", text) .. ");"
					assert(mission.trig.actions[i] == call, "trig.actions[" .. i .. "] is not a_do_script(<the action text>)")
					scripts[#scripts + 1] = text
				end
			end
		end
	end
	return scripts
end

-- The highest number N among a dictionary's DictKey_*_N keys.
local function max_dict_id(dictionary)
	local max = 0
	for k in pairs(dictionary) do
		local id = assert(tonumber(k:match("^DictKey_.*_(%d+)$")), "key " .. k)
		max = math.max(max, id)
	end
	return max
end

for _, n in ipairs({"probe-hot-detach-fixed", "probe-hot-contact-fixed", "probe-hot-explode-alt"}) do
	test(n .. " keeps no start script in its dictionary", function()
		local m = load_global(mission_src(n) .. "/mission", "mission")
		local d = load_global(mission_src(n) .. "/l10n/DEFAULT/dictionary", "dictionary")
		for k in pairs(d) do
			assert(not k:find("^DictKey_ActionText_"), "dictionary entry " .. k)
		end
		assert(m.maxDictId == max_dict_id(d), "maxDictId " .. tostring(m.maxDictId))
	end)
end

test("no a_do_script action in any mission has a KeyDict_text", function()
	local p = assert(io.popen("find " .. shell_quote(MOD_DIR .. "/Missions/src") .. " -mindepth 1 -maxdepth 1 -type d"))
	local count = 0
	for dir in p:lines() do
		local m = load_global(dir .. "/mission", "mission")
		for i, rule in pairs(m.trigrules or {}) do
			for _, a in pairs(rule.actions or {}) do
				assert(not (a.predicate == "a_do_script" and a.KeyDict_text ~= nil), dir .. " trigger " .. i .. " has a KeyDict_text")
			end
		end
		count = count + 1
	end
	p:close()
	assert(count > 0, "no missions")
end)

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
	local scripts = start_scripts(m)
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
	local s = start_scripts(m)[1]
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

-- Checks that a mission's .miz holds the dictionary of its src folder. run.lua
-- checks the mission file.
local function assert_miz_dictionary(n)
	local entry = "l10n/DEFAULT/dictionary"
	local p = assert(io.popen("unzip -p " .. shell_quote(MOD_DIR .. "/Missions/" .. n .. ".miz") .. " " .. entry))
	local packed = p:read("*a")
	p:close()
	local f = assert(io.open(mission_src(n) .. "/" .. entry, "rb"))
	local src = f:read("*a")
	f:close()
	assert(packed == src, n .. ".miz's dictionary differs from src")
end

do
	local p = assert(io.popen("find " .. shell_quote(MOD_DIR .. "/Missions/src") .. " -mindepth 1 -maxdepth 1 -type d"))
	for dir in p:lines() do
		local n = dir:match("[^/]*$")
		test(n .. ".miz holds the src dictionary", function()
			assert_miz_dictionary(n)
		end)
	end
	p:close()
end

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
	local scripts = start_scripts(m)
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
	local s = start_scripts(m)[1]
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

test("probe-cold-refuel stays on efm-probe with 50 kg of fuel", function()
	local u = only_unit(load_global(mission_src("probe-cold-refuel") .. "/mission", "mission"))
	assert(u.type == "efm-probe", "type " .. tostring(u.type))
	assert(u.payload.fuel == 50, "fuel " .. tostring(u.payload.fuel))
end)

local EXPLODE_ALT = "probe-hot-explode-alt"

-- The ground height H at both blast zones: the surface height the probe logged
-- at the Kutaisi parking spot of probe-cold-refuel (ed_fm_set_surface h,
-- 45.010047912597656 m, fixtures/dcs/refuel.log line 1019), rounded to whole
-- meters. The mission's start script logs land.getHeight at each zone to confirm
-- it in DCS.
local EXPLODE_ALT_H = 45

-- The static object of a mission's static group named n.
local function static_unit(mission, n)
	for _, side in pairs(mission.coalition) do
		for _, country in pairs(side.country or {}) do
			for _, group in pairs((country.static or {}).group or {}) do
				if group.name == n then
					assert(#group.units == 1, n .. " has " .. #group.units .. " units")
					return group.units[1], group
				end
			end
		end
	end
	error("no static group " .. n)
end

local function zone_named(mission, n)
	for i, z in pairs(mission.triggers.zones) do
		if z.name == n then
			return i, z
		end
	end
	error("no zone " .. n)
end

test(EXPLODE_ALT .. " is t6-probe-hot with its own probe name", function()
	local m = load_global(mission_src(EXPLODE_ALT) .. "/mission", "mission")
	local t = load_global(mission_src("t6-probe-hot") .. "/mission", "mission")
	local u, tu = only_unit(m), only_unit(t)
	assert(u.type == "efm-probe", "type " .. tostring(u.type))
	assert(u.name == "Probe Hot Explode Alt", "name " .. tostring(u.name))
	for _, k in ipairs({"x", "y", "heading", "alt", "alt_type"}) do
		assert(u[k] == tu[k], "unit " .. k .. " " .. tostring(u[k]))
	end
	assert(u.payload.fuel == tu.payload.fuel, "fuel " .. tostring(u.payload.fuel))
	local p = m.coalition.blue.country[1].helicopter.group[1].route.points[1]
	assert(p.type == "TakeOffGroundHot", "point type " .. tostring(p.type))
	assert(m.theatre == t.theatre, "theatre " .. tostring(m.theatre))
end)

test(EXPLODE_ALT .. " has a stock static at each zone's center, far from the probe", function()
	local m = load_global(mission_src(EXPLODE_ALT) .. "/mission", "mission")
	local u = only_unit(m)
	local _, za = zone_named(m, "Zone A")
	local _, zb = zone_named(m, "Zone B")
	assert(math.sqrt((za.x - zb.x) ^ 2 + (za.y - zb.y) ^ 2) >= 100, "zones under 100 m apart")
	-- Beside probe-cold-refuel's parking spot, where H was logged.
	local c = only_unit(load_global(mission_src("probe-cold-refuel") .. "/mission", "mission"))
	for n, z in pairs({A = za, B = zb}) do
		assert(z.radius == 1, "zone " .. n .. " radius " .. tostring(z.radius))
		local d = math.sqrt((z.x - c.x) ^ 2 + (z.y - c.y) ^ 2)
		assert(d >= 100 and d <= 300, "zone " .. n .. " is " .. d .. " m from the parking spot")
		assert(math.sqrt((z.x - u.x) ^ 2 + (z.y - u.y) ^ 2) > 10000, "zone " .. n .. " within 10 km of the probe")
		local s, g = static_unit(m, "Static " .. n)
		assert(s.name == "Static " .. n, "static name " .. tostring(s.name))
		-- A stock unarmed ground vehicle, as a static object (test choice).
		assert(s.type == "Hummer" and s.category == "Unarmed", "static " .. n .. " " .. tostring(s.type))
		assert(s.x == z.x and s.y == z.y and g.x == z.x and g.y == z.y, "static " .. n .. " is not at its zone's center")
		assert(g.dead == false, "static " .. n .. " starts dead")
	end
end)

test(EXPLODE_ALT .. " blasts zone A at altitude 1 and zone B at H + 1", function()
	local m = load_global(mission_src(EXPLODE_ALT) .. "/mission", "mission")
	local want = {
		["Zone A"] = {seconds = 10, altitude = 1},
		["Zone B"] = {seconds = 20, altitude = EXPLODE_ALT_H + 1},
	}
	local blasts = 0
	for i, rule in pairs(m.trigrules) do
		local a = rule.actions[1]
		if a.predicate == "a_explosion" then
			blasts = blasts + 1
			assert(#rule.actions == 1, "blast " .. i .. " has " .. #rule.actions .. " actions")
			local z = assert(m.triggers.zones[a.zone], "blast " .. i .. " names no zone")
			local w = assert(want[z.name], "blast " .. i .. " in zone " .. tostring(z.name))
			want[z.name] = nil
			assert(rule.predicate == "triggerOnce" and rule.rules[1].predicate == "c_time_after", "blast " .. i .. " is not a one-time timed trigger")
			assert(rule.rules[1].seconds == w.seconds, "blast " .. i .. " at " .. tostring(rule.rules[1].seconds) .. " s")
			assert(a.altitude == w.altitude, "blast " .. i .. " altitude " .. tostring(a.altitude))
			-- 10, the smallest volume of probe-hot-damage, a test value.
			assert(a.volume == 10, "blast " .. i .. " volume " .. tostring(a.volume))
			local call = string.format("a_explosion(%d, %d, %d); mission.trig.func[%d]=nil;", a.zone, a.altitude, a.volume, i)
			assert(m.trig.actions[i] == call, "trig.actions[" .. i .. "] " .. tostring(m.trig.actions[i]))
			assert(m.trig.conditions[i] == "return(c_time_after(" .. w.seconds .. ") )", "trig.conditions[" .. i .. "]")
			assert(m.trig.func[i] == "if mission.trig.conditions[" .. i .. "]() then mission.trig.actions[" .. i .. "]() end", "trig.func[" .. i .. "]")
		end
	end
	assert(blasts == 2, blasts .. " blasts")
end)

test(EXPLODE_ALT .. " has a start script that logs ground heights, deaths and life", function()
	local dir = mission_src(EXPLODE_ALT)
	local m = load_global(dir .. "/mission", "mission")
	local scripts = start_scripts(m)
	assert(#scripts == 1, #scripts .. " start scripts")
	local s = scripts[1]
	assert(s:find("land.getHeight(", 1, true), "script does not name land.getHeight")
	assert(s:find("S_EVENT_DEAD", 1, true), "script does not name S_EVENT_DEAD")
	assert(s:find("EFMPROBE BOOM", 1, true), "script does not log EFMPROBE BOOM")
end)

-- Runs the start script with stubs of the DCS mission scripting calls it makes,
-- and checks the lines it logs.
test(EXPLODE_ALT .. "'s start script logs each zone's ground, each death and each static's life", function()
	local dir = mission_src(EXPLODE_ALT)
	local m = load_global(dir .. "/mission", "mission")
	local s = start_scripts(m)[1]
	local chunk = assert(loadstring(s, EXPLODE_ALT .. " start script"))
	local zones = {}
	for _, z in pairs(m.triggers.zones) do
		-- trigger.misc.getZone gives point as x, height, z, the map's y as z [unverified].
		zones[z.name] = {point = {x = z.x, y = 0, z = z.y}, radius = z.radius}
	end
	local heights = {["Zone A"] = 45.0125, ["Zone B"] = 44.5}
	local logs, handlers, scheduled, clock = {}, {}, {}, 0
	local statics = {
		["Static A"] = {isExist = function() return true end, getLife = function() return 3 end},
	}
	local DEAD = 8
	setfenv(chunk, {
		string = string,
		tostring = tostring,
		ipairs = ipairs,
		pcall = pcall,
		env = {info = function(l) logs[#logs + 1] = l end},
		land = {
			getHeight = function(p)
				assert(p.z == nil, "land.getHeight takes x and z as x and y")
				for n, z in pairs(zones) do
					if p.x == z.point.x and p.y == z.point.z then
						return heights[n]
					end
				end
				error("land.getHeight away from a zone center")
			end,
		},
		trigger = {misc = {getZone = function(n) return zones[n] end}},
		world = {
			event = {S_EVENT_DEAD = DEAD},
			addEventHandler = function(h) handlers[#handlers + 1] = h end,
		},
		StaticObject = {getByName = function(n) return statics[n] end},
		timer = {
			getTime = function() return clock end,
			scheduleFunction = function(fn, a, t) scheduled[#scheduled + 1] = {fn = fn, arg = a, t = t} end,
		},
	})
	chunk()
	assert(#handlers == 1, #handlers .. " event handlers")
	assert(#scheduled == 2 and scheduled[1].t == 15 and scheduled[2].t == 25, "life checks are not at 15 s and 25 s")
	local h = handlers[1]
	clock = 10.03125
	h:onEvent({id = 1, initiator = {getName = function() return "Other" end}}) -- not S_EVENT_DEAD
	h:onEvent({id = DEAD, initiator = {getName = function() return "Static A" end}})
	clock = 12.5
	h:onEvent({id = DEAD})
	clock = 15
	assert(scheduled[1].fn(scheduled[1].arg, 15) == nil, "the life check repeats")
	assert(logs[1] == "EFMPROBE BOOM t=0.000 zone=Zone A ground=45.01", "line " .. tostring(logs[1]))
	assert(logs[2] == "EFMPROBE BOOM t=0.000 zone=Zone B ground=44.50", "line " .. tostring(logs[2]))
	assert(logs[3] == "EFMPROBE BOOM t=10.031 dead=Static A", "dead line " .. tostring(logs[3]))
	assert(logs[4] == "EFMPROBE BOOM t=12.500 dead=none", "dead line with no initiator " .. tostring(logs[4]))
	assert(logs[5] == "EFMPROBE BOOM t=15.000 static=Static A life=3", "life line " .. tostring(logs[5]))
	assert(logs[6] == "EFMPROBE BOOM t=15.000 static=Static B life=none", "life line of a missing static " .. tostring(logs[6]))
	assert(#logs == 6, #logs .. " lines")
end)

test("t6-probe-hot stays without triggers, zones or statics", function()
	local m = load_global(mission_src("t6-probe-hot") .. "/mission", "mission")
	assert(next(m.trigrules) == nil and next(m.triggers.zones) == nil, "t6-probe-hot has a trigger or zone")
	assert(m.coalition.blue.country[1].static == nil, "t6-probe-hot has a static")
end)

local AIR_INERTIA = "probe-air-inertia"

-- The value of INERTIA_FUEL_KG in the probe's inertia.rs, read from the source,
-- so the mission's fuel cannot drift from the constant that arms the inertia mode.
local function inertia_fuel_kg()
	local f = assert(io.open(MOD_DIR .. "/../src/inertia.rs", "rb"))
	local src = f:read("*a")
	f:close()
	local v = src:match("pub const INERTIA_FUEL_KG: f64 = ([%d%.]+);")
	return assert(tonumber(v), "inertia.rs defines no INERTIA_FUEL_KG")
end

-- The inertia missions and the type each flies.
local INERTIA_MISSIONS = {
	{ name = AIR_INERTIA, type_name = "efm-probe-inertia" },
	{ name = "probe-air-inertia-neg", type_name = "efm-probe-inertia-neg" },
}

for _, case in ipairs(INERTIA_MISSIONS) do
	local name, type_name = case.name, case.type_name
	test(name .. " flies " .. type_name .. " with INERTIA_FUEL_KG of fuel", function()
		local u = only_unit(load_global(mission_src(name) .. "/mission", "mission"))
		assert(u.type == type_name, "type " .. tostring(u.type))
		local kg = inertia_fuel_kg()
		assert(kg == 110, "INERTIA_FUEL_KG " .. kg) -- 110 kg, a test value
		assert(u.payload.fuel == kg, "fuel " .. tostring(u.payload.fuel))
	end)

	test(name .. " is t7-probe-air's air start in calm air", function()
		local m = load_global(mission_src(name) .. "/mission", "mission")
		local a = load_global(mission_src("t7-probe-air") .. "/mission", "mission")
		local u, au = only_unit(m), only_unit(a)
		for _, k in ipairs({"x", "y", "alt", "alt_type", "speed", "heading"}) do
			assert(u[k] == au[k], "unit " .. k .. " " .. tostring(u[k]))
		end
		-- 500 m, a test value: a fall from there lasts about 10 s, past the moment's
		-- window and the seconds after it.
		assert(u.alt == 500 and u.alt_type == "BARO", "alt " .. tostring(u.alt))
		local g = m.coalition.blue.country[1].helicopter.group[1]
		local p = g.route.points[1]
		assert(p.type == "Turning Point" and p.action == "Turning Point", "point type " .. tostring(p.type))
		assert(p.alt == u.alt, "point alt " .. tostring(p.alt))
		assert(m.theatre == a.theatre, "theatre " .. tostring(m.theatre))
		local w = m.weather
		for _, k in ipairs({"atGround", "at2000", "at8000"}) do
			assert(w.wind[k].speed == 0, "wind " .. k .. " " .. tostring(w.wind[k].speed))
		end
		assert(w.groundTurbulence == 0, "groundTurbulence " .. tostring(w.groundTurbulence))
	end)

	test(name .. " has no trigger", function()
		local m = load_global(mission_src(name) .. "/mission", "mission")
		assert(next(m.trigrules) == nil and next(m.trig.funcStartup) == nil and next(m.trig.func) == nil, name .. " has a trigger")
	end)
end

-- Asserts that x and y are equal in full, tables key by key in both directions,
-- except at the paths in `differ`, where they must differ.
local function assert_same_but(x, y, differ, path)
	path = path or ""
	if differ[path] then
		assert(x ~= y, path .. " is the same: " .. tostring(x))
		return
	end
	if type(x) ~= "table" or type(y) ~= "table" then
		assert(x == y, path .. ": " .. tostring(x) .. " ~= " .. tostring(y))
		return
	end
	local keys = {}
	for k in pairs(x) do keys[k] = true end
	for k in pairs(y) do keys[k] = true end
	for k in pairs(keys) do
		assert_same_but(x[k], y[k], differ, path .. "/" .. tostring(k))
	end
end

test("probe-air-inertia-neg is probe-air-inertia with only its type and names changed", function()
	local m = load_global(mission_src("probe-air-inertia-neg") .. "/mission", "mission")
	local a = load_global(mission_src(AIR_INERTIA) .. "/mission", "mission")
	local group = "/coalition/blue/country/1/helicopter/group/1"
	assert_same_but(a, m, {
		[group .. "/name"] = true,
		[group .. "/units/1/name"] = true,
		[group .. "/units/1/type"] = true,
	})
	for _, f in ipairs({"options", "theatre", "warehouses", "l10n/DEFAULT/dictionary", "l10n/DEFAULT/mapResource"}) do
		local x = assert(io.open(mission_src(AIR_INERTIA) .. "/" .. f, "rb"))
		local y = assert(io.open(mission_src("probe-air-inertia-neg") .. "/" .. f, "rb"))
		assert(x:read("*a") == y:read("*a"), f .. " differs")
		x:close()
		y:close()
	end
end)

-- The force-feedback missions: probe-hot-fixed with the marker fuel of one script.
local FFB = {
	{ name = "probe-hot-ffb-center", const = "CENTER_FUEL_KG", kg = 160, unit = "Probe Hot FFB Center" },
	{ name = "probe-hot-ffb-stiffness", const = "STIFFNESS_FUEL_KG", kg = 170, unit = "Probe Hot FFB Stiffness" },
	{ name = "probe-hot-ffb-shake", const = "SHAKE_FUEL_KG", kg = 180, unit = "Probe Hot FFB Shake" },
}

-- The value of a marker fuel constant in the probe's ffb.rs, read from the source,
-- so a mission's fuel cannot drift from the constant that arms its script.
local function ffb_fuel_kg(const)
	local f = assert(io.open(MOD_DIR .. "/../src/ffb.rs", "rb"))
	local src = f:read("*a")
	f:close()
	local v = src:match("pub const " .. const .. ": f64 = ([%d%.]+);")
	return assert(tonumber(v), "ffb.rs defines no " .. const)
end

for _, c in ipairs(FFB) do
	test(c.name .. " flies efm-probe-fixed with " .. c.const .. " of fuel", function()
		local u = only_unit(load_global(mission_src(c.name) .. "/mission", "mission"))
		assert(u.type == "efm-probe-fixed", "type " .. tostring(u.type))
		local kg = ffb_fuel_kg(c.const)
		assert(kg == c.kg, c.const .. " " .. kg) -- a test value
		assert(u.payload.fuel == kg, "fuel " .. tostring(u.payload.fuel))
		assert(u.name == c.unit, "name " .. tostring(u.name))
	end)

	test(c.name .. " is probe-hot-fixed's hot start with no trigger", function()
		local m = load_global(mission_src(c.name) .. "/mission", "mission")
		local f = load_global(mission_src("probe-hot-fixed") .. "/mission", "mission")
		local u, fu = only_unit(m), only_unit(f)
		for _, k in ipairs({"x", "y", "alt", "alt_type", "speed", "heading"}) do
			assert(u[k] == fu[k], "unit " .. k .. " " .. tostring(u[k]))
		end
		local p = m.coalition.blue.country[1].helicopter.group[1].route.points[1]
		assert(p.type == "TakeOffGroundHot", "point type " .. tostring(p.type))
		assert(p.action == "From Ground Area Hot", "point action " .. tostring(p.action))
		assert(m.theatre == f.theatre, "theatre " .. tostring(m.theatre))
		assert(next(m.trigrules) == nil and next(m.trig.funcStartup) == nil and next(m.trig.func) == nil, c.name .. " has a trigger")
		assert_miz_dictionary(c.name)
	end)
end
