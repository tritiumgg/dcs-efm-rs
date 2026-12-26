-- Checks of PROBE_VARIANTS, run by run.lua.

-- Every cell of the MI-24W collision shell (mi-24v-collision.edm), with its id in
-- DCS's Damage.lua, PWD (60) included (read from ED's files).
local MI24W_SHELL =
{
	[0] = "NOSE_CENTER", [3] = "COCKPIT", [4] = "CABIN_LEFT_SIDE", [5] = "CABIN_RIGHT_SIDE",
	[7] = "GUN", [9] = "FUSELAGE_LEFT_SIDE", [10] = "FUSELAGE_RIGHT_SIDE",
	[11] = "ENGINE_L", [12] = "ENGINE_R", [23] = "WING_L_OUT", [24] = "WING_R_OUT",
	[35] = "WING_L_IN", [36] = "WING_R_IN", [45] = "STABILIZER_L_OUT",
	[46] = "STABILIZER_R_OUT", [55] = "TAIL", [56] = "TAIL_LEFT_SIDE",
	[57] = "TAIL_RIGHT_SIDE", [58] = "TAIL_BOTTOM", [59] = "NOSE_BOTTOM", [60] = "PWD",
	[64] = "BLADE_1_IN", [67] = "BLADE_2_IN", [70] = "BLADE_3_IN", [73] = "BLADE_4_IN",
	[76] = "BLADE_5_IN", [82] = "FUSELAGE_BOTTOM", [83] = "FRONT_WHEEL",
	[84] = "LEFT_WHEEL", [85] = "RIGHT_WHEEL",
}

local SHELL_NAMES = {}
for _, name in pairs(MI24W_SHELL) do
	SHELL_NAMES[name] = true
end

local function same_vec(a, b)
	return type(a) == "table" and a[1] == b[1] and a[2] == b[2] and a[3] == b[3]
end

test("variant names are unique", function()
	local seen = {}
	for _, v in ipairs(PROBE_VARIANTS) do
		assert(not seen[v.name], "two variants named " .. v.name)
		seen[v.name] = true
	end
end)

test("efm-probe-fixed exists on the MI-24W shape", function()
	local v = assert(variant("efm-probe-fixed"), "no variant efm-probe-fixed")
	assert(v.shape == "MI-24W", "shape " .. tostring(v.shape))
end)

test("efm-probe-fixed's damage table is the MI-24W shell, cell 60 included", function()
	local v = assert(variant("efm-probe-fixed"), "no variant efm-probe-fixed")
	for id, name in pairs(MI24W_SHELL) do
		assert(v.damage[id], "no damage cell " .. id .. " (" .. name .. ")")
	end
	for id in pairs(v.damage) do
		assert(MI24W_SHELL[id], "damage cell " .. id .. " is not in the shell")
	end
end)

test("efm-probe-fixed's posts have pos and a shell cell name", function()
	local v = assert(variant("efm-probe-fixed"), "no variant efm-probe-fixed")
	assert(#v.suspension == 3, #v.suspension .. " posts")
	for i, post in ipairs(v.suspension) do
		assert(type(post.pos) == "table" and #post.pos == 3, "post " .. i .. " has no pos")
		assert(SHELL_NAMES[post.collision_shell_name], "post " .. i .. " collision_shell_name " .. tostring(post.collision_shell_name) .. " is not a shell cell")
		assert(MI24W_SHELL[post.damage_element] == post.collision_shell_name, "post " .. i .. " damage_element and collision_shell_name differ")
	end
end)

test("efm-probe-fixed's posts sit at the gear positions", function()
	local v = assert(variant("efm-probe-fixed"), "no variant efm-probe-fixed")
	local m, n = v.main_gear_pos, v.nose_gear_pos
	assert(same_vec(v.suspension[1].pos, n), "nose post is not at nose_gear_pos")
	assert(same_vec(v.suspension[2].pos, {m[1], m[2], -m[3]}), "left post is not at main_gear_pos mirrored")
	assert(same_vec(v.suspension[3].pos, m), "right post is not at main_gear_pos")
end)

test("efm-probe keeps its damage table without cell 60", function()
	local v = assert(variant("efm-probe"), "no variant efm-probe")
	assert(v.damage[60] == nil, "efm-probe has cell 60")
	for _, post in ipairs(v.suspension) do
		assert(post.pos == nil and post.collision_shell_name == nil, "efm-probe's posts changed")
	end
end)

-- Loads entry.lua with stubs of the DCS globals it calls and returns the cockpit
-- folder it passes make_flyable for each type name. The stubs get copies of the
-- variants, so entry.lua's writes to fm do not reach PROBE_VARIANTS.
local function flyable_cockpits()
	local copies = {}
	for i, v in ipairs(PROBE_VARIANTS) do
		copies[i] = {name = v.name, cockpit = v.cockpit, fm = {}}
	end
	local cockpits = {}
	local env = {
		_ = function(s) return s end,
		current_mod_path = "MOD",
		declare_plugin = function() end,
		mount_vfs_sound_path = function() end,
		plugin_done = function() end,
		ipairs = ipairs,
		make_flyable = function(name, cockpit) cockpits[name] = cockpit end,
	}
	env.dofile = function() env.PROBE_VARIANTS = copies end
	local chunk = assert(loadfile(MOD_DIR .. "/entry.lua"))
	setfenv(chunk, env)
	chunk()
	return cockpits
end

-- Runs a cockpit folder's mainpanel_init.lua and returns the globals it sets.
local function mainpanel_globals(folder)
	local chunk = assert(loadfile(MOD_DIR .. folder .. "mainpanel_init.lua"))
	local env = {}
	setfenv(chunk, env)
	chunk()
	return env
end

-- Asserts that variant v has efm-probe-fixed's shape, wreck, gear positions,
-- damage cells and posts, and returns efm-probe-fixed.
local function assert_like_fixed(v)
	local f = assert(variant("efm-probe-fixed"), "no variant efm-probe-fixed")
	assert(v.shape == f.shape and v.wreck == f.wreck, "shape or wreck differs from efm-probe-fixed")
	assert(same_vec(v.main_gear_pos, f.main_gear_pos) and same_vec(v.nose_gear_pos, f.nose_gear_pos), "gear positions differ")
	for id in pairs(f.damage) do
		assert(v.damage[id], "no damage cell " .. id)
	end
	for id in pairs(v.damage) do
		assert(f.damage[id], "extra damage cell " .. id)
	end
	assert(#v.suspension == #f.suspension, "post count differs")
	for i, post in ipairs(v.suspension) do
		assert(same_vec(post.pos, f.suspension[i].pos), "post " .. i .. " pos differs")
		assert(post.collision_shell_name == f.suspension[i].collision_shell_name, "post " .. i .. " cell differs")
	end
	return f
end

test("efm-probe-noshape is efm-probe-fixed with its own cockpit folder", function()
	local v = assert(variant("efm-probe-noshape"), "no variant efm-probe-noshape")
	assert(v.cockpit == "/Cockpit/ScriptsNoShape/", "cockpit " .. tostring(v.cockpit))
	assert_like_fixed(v)
end)

test("efm-probe-noshape's cockpit folder exists and names no shape", function()
	local env = mainpanel_globals("/Cockpit/ScriptsNoShape/")
	assert(env.shape_name == nil, "shape_name " .. tostring(env.shape_name))
	assert(io.open(MOD_DIR .. "/Cockpit/ScriptsNoShape/device_init.lua"), "no device_init.lua")
end)

test("the shared cockpit folder still names a shape", function()
	assert(mainpanel_globals("/Cockpit/Scripts/").shape_name, "Cockpit/Scripts names no shape")
end)

test("entry.lua flies efm-probe-noshape with its folder and every other type with Cockpit/Scripts", function()
	local cockpits = flyable_cockpits()
	for _, v in ipairs(PROBE_VARIANTS) do
		local want = v.name == "efm-probe-noshape" and "MOD/Cockpit/ScriptsNoShape/" or "MOD/Cockpit/Scripts/"
		assert(cockpits[v.name] == want, v.name .. " flies cockpit " .. tostring(cockpits[v.name]))
	end
	assert(cockpits["efm-probe-noshape"], "entry.lua does not fly efm-probe-noshape")
end)

-- Returns the table add_aircraft got for a type name.
local function added(name)
	for _, t in ipairs(ADDED) do
		if t.Name == name then
			return t
		end
	end
end

-- Runs Sounds/sdef/<name>.sdef and returns the globals it sets, or nil if there is no such file.
local function sdef(name)
	local chunk = loadfile(MOD_DIR .. "/Sounds/sdef/" .. name .. ".sdef")
	if not chunk then
		return nil
	end
	local env = {}
	setfenv(chunk, env)
	chunk()
	return env
end

local function shell_quote(s)
	return "'" .. s:gsub("'", "'\\''") .. "'"
end

-- The files under Sounds/ named by an sdef's wave, a path relative to Sounds/
-- without extension (read from ED's files), with any extension or none. File
-- names compare without case, as Windows's file system does; whether DCS's own
-- lookup ignores case is [unverified]. The folder path compares with case.
local function wave_files(wave)
	local dir, base = ("/" .. wave):match("^(.*)/([^/]*)$")
	base = base:lower()
	local found = {}
	local p = assert(io.popen("find " .. shell_quote(MOD_DIR .. "/Sounds" .. dir) .. " -maxdepth 1 -type f 2>/dev/null"))
	for l in p:lines() do
		local file = l:match("[^/]*$"):lower()
		if file == base or file:sub(1, #base + 1) == base .. "." then
			found[#found + 1] = l
		end
	end
	p:close()
	return found
end

local NOWAVE_SOUND = "Aircrafts/Engines/EfmProbeNoWave"

test("efm-probe-nowave is efm-probe-fixed with the EfmProbeNoWave rotor sound", function()
	local v = assert(variant("efm-probe-nowave"), "no variant efm-probe-nowave")
	local f = assert_like_fixed(v)
	assert(v.cockpit == f.cockpit, "cockpit " .. tostring(v.cockpit))
	local t = assert(added("efm-probe-nowave"), "add_aircraft did not get efm-probe-nowave")
	assert(t.sound_name == NOWAVE_SOUND, "sound_name " .. tostring(t.sound_name))
	assert(t.engine_data.sound_name == added("efm-probe-fixed").engine_data.sound_name, "engine sound differs from efm-probe-fixed")
end)

test("every other type keeps the EfmProbeRotor rotor sound", function()
	for _, t in ipairs(ADDED) do
		if t.Name ~= "efm-probe-nowave" then
			assert(t.sound_name == "Aircrafts/Engines/EfmProbeRotor", t.Name .. " sound_name " .. tostring(t.sound_name))
		end
	end
end)

test("the EfmProbeNoWave sdef exists and its wave file does not", function()
	local s = assert(sdef(NOWAVE_SOUND), "no Sounds/sdef/" .. NOWAVE_SOUND .. ".sdef")
	assert(type(s.wave) == "string" and s.wave ~= "", "no wave")
	local found = wave_files(s.wave)
	assert(#found == 0, "wave " .. s.wave .. " exists: " .. table.concat(found, ", "))
end)

test("every sound a type names has an sdef", function()
	for _, t in ipairs(ADDED) do
		for _, name in ipairs({t.sound_name, t.engine_data.sound_name}) do
			assert(sdef(name), t.Name .. " names " .. name .. ", which has no sdef")
		end
	end
end)

test("every sdef but EfmProbeNoWave names a wave the mod ships", function()
	local p = assert(io.popen("find " .. shell_quote(MOD_DIR .. "/Sounds/sdef") .. " -name '*.sdef'"))
	local n = 0
	for l in p:lines() do
		local name = l:match("/Sounds/sdef/(.*)%.sdef$")
		if name ~= NOWAVE_SOUND then
			n = n + 1
			local s = assert(sdef(name), "cannot load " .. l)
			assert(#wave_files(s.wave) > 0, name .. " names wave " .. tostring(s.wave) .. ", which the mod does not ship")
		end
	end
	p:close()
	assert(n > 0, "no other sdef")
end)

test("efm-probe-fixed-detach is efm-probe-fixed with efm-probe-detach's damage strengths and life", function()
	local v = assert(variant("efm-probe-fixed-detach"), "no variant efm-probe-fixed-detach")
	local f = assert_like_fixed(v)
	assert(v.cockpit == f.cockpit, "cockpit " .. tostring(v.cockpit))
	local d = assert(variant("efm-probe-detach"), "no variant efm-probe-detach")
	assert(v.life == d.life, "life " .. tostring(v.life))
	for id, cell in pairs(v.damage) do
		local want = d.damage[id] or d.damage[0] -- cell 60 is not in efm-probe-detach; it gets the strength of the other cells
		assert(cell.critical_damage == want.critical_damage, "cell " .. id .. " critical_damage " .. tostring(cell.critical_damage))
	end
	assert(v.damage[55].droppable == true and v.damage[55].droppable_shape == d.damage[55].droppable_shape, "tail cell is not droppable as efm-probe-detach's")
	local t = assert(added("efm-probe-fixed-detach"), "add_aircraft did not get efm-probe-fixed-detach")
	assert(t.sound_name == added("efm-probe-fixed").sound_name, "sound_name " .. tostring(t.sound_name))
end)

test("efm-probe-fixed-detach's TAIL cell has draw argument 81, as ED's Mi-24P TAIL cell", function()
	local v = assert(variant("efm-probe-fixed-detach"), "no variant efm-probe-fixed-detach")
	local args = v.damage[55].args
	assert(type(args) == "table" and #args == 1 and args[1] == 81, "cell 55 args " .. tostring(args and table.concat(args, ",")))
	for id, cell in pairs(v.damage) do
		assert(id == 55 or cell.args == nil, "cell " .. id .. " has args")
	end
end)

test("no other type's damage cells have args", function()
	for _, v in ipairs(PROBE_VARIANTS) do
		if v.name ~= "efm-probe-fixed-detach" then
			for id, cell in pairs(v.damage) do
				assert(cell.args == nil, v.name .. " cell " .. id .. " has args")
			end
		end
	end
end)

-- The inertia types and their four moment_of_inertia values. Test values: forward,
-- up and right axes, then the fourth value.
local INERTIA_TYPES =
{
	["efm-probe-inertia"] = {2000.0, 10000.0, 10000.0, 1000.0},
	["efm-probe-inertia-neg"] = {2000.0, 10000.0, 10000.0, -500.0},
}

for name, want in pairs(INERTIA_TYPES) do
	test(name .. " is efm-probe-fixed with a fourth moment_of_inertia value of " .. want[4], function()
		local v = assert(variant(name), "no variant " .. name)
		local f = assert_like_fixed(v)
		assert(v.cockpit == f.cockpit, "cockpit " .. tostring(v.cockpit))
		assert(v.life == f.life, "life " .. tostring(v.life))
		local t = assert(added(name), "add_aircraft did not get " .. name)
		assert(t.sound_name == added("efm-probe-fixed").sound_name, "sound_name " .. tostring(t.sound_name))
		local i = v.fm.moment_of_inertia
		assert(#i == 4, #i .. " moment_of_inertia values")
		for k = 1, 4 do
			assert(i[k] == want[k], "moment_of_inertia[" .. k .. "] " .. tostring(i[k]))
		end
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

test("efm-probe-inertia-neg is efm-probe-inertia with only its names and fourth value changed", function()
	local a = assert(variant("efm-probe-inertia"), "no variant efm-probe-inertia")
	local b = assert(variant("efm-probe-inertia-neg"), "no variant efm-probe-inertia-neg")
	assert_same_but(a, b, {
		["/name"] = true,
		["/display_name"] = true,
		["/product_of_inertia"] = true,
		["/fm/moment_of_inertia/4"] = true,
	})
	assert_same_but(added("efm-probe-inertia"), added("efm-probe-inertia-neg"), {
		["/Name"] = true,
		["/DisplayName"] = true,
		["/shape_table_data/1/username"] = true,
	})
end)

test("every other type sets a fourth moment_of_inertia value of 0", function()
	local f = assert(variant("efm-probe-fixed"), "no variant efm-probe-fixed").fm.moment_of_inertia
	for _, v in ipairs(PROBE_VARIANTS) do
		if not INERTIA_TYPES[v.name] then
			local i = v.fm.moment_of_inertia
			assert(#i == 4 and i[4] == 0, v.name .. " moment_of_inertia[4] " .. tostring(i[4]))
			for k = 1, 3 do
				assert(i[k] == f[k], v.name .. " moment_of_inertia[" .. k .. "] " .. tostring(i[k]))
			end
		end
	end
end)
