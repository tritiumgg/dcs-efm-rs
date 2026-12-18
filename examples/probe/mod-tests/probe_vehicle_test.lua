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
