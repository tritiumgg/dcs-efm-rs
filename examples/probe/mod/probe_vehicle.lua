-- The probe vehicle: a placeholder helicopter drawn with a stock DCS shape. Every
-- number here is a made-up round test value, not data of any aircraft. The field
-- names follow ED's own aircraft definitions in the DCS install (read from ED's files) [unverified].

-- One post of the suspension table DCS passes to the EFM's ground model [unverified].
-- damage_element links the post to a damage cell id, as in ED's helicopter
-- suspension tables, FM/Config.lua of the OH-58D, SA342 and AH-64D (read from ED's
-- files) [unverified]. extra adds fields: SA342's posts also name a cell of the
-- shape's collision shell (collision_shell_name) and a position (pos) (read from
-- ED's files).
local function probe_wheel(arg_post, arg_amortizer, damage_element, extra)
	local post = {
		amortizer_min_length                 = 0.0, -- test value
		amortizer_max_length                 = 0.3, -- test value
		amortizer_basic_length               = 0.3, -- test value
		amortizer_spring_force_factor        = 1000000.0, -- test value
		amortizer_spring_force_factor_rate   = 2.0, -- test value
		amortizer_static_force               = 10000.0, -- test value, N
		amortizer_reduce_length              = 0.2, -- test value
		amortizer_direct_damper_force_factor = 10000.0, -- test value
		amortizer_back_damper_force_factor   = 10000.0, -- test value
		allowable_hard_contact_length        = 0.2, -- test value
		wheel_radius                         = 0.3, -- test value
		wheel_static_friction_factor         = 0.8, -- test value
		wheel_side_friction_factor           = 0.5, -- test value
		wheel_roll_friction_factor           = 0.05, -- test value
		wheel_glide_friction_factor          = 0.5, -- test value
		wheel_damage_force_factor            = 500.0, -- test value
		arg_post                             = arg_post,
		arg_amortizer                        = arg_amortizer,
		damage_element                       = damage_element,
	}
	for k, v in pairs(extra or {}) do
		post[k] = v
	end
	return post
end

-- Damage cells, in the numeric form of ED's Ka-50 and SA342 definitions:
-- [cell id] = {critical_damage = n, ...}. The ids are DCS's own, from damage_cells in
-- DCS's Scripts/Aircrafts/_Common/Damage.lua (read from ED's files). ED's OH-58D
-- blade cells declare droppable = true and droppable_shape (read from ED's files);
-- that a failed cell then drops that shape is [unverified].
-- cells lists {id, name}; every cell gets critical_damage `strength` (5 if nil),
-- and the tail cell (55) is droppable as tail_shape, with critical_damage
-- `tail_strength` (`strength` if nil).
local function probe_damage(cells, tail_shape, strength, tail_strength)
	local t = {}
	for _, c in ipairs(cells) do
		t[c[1]] = {critical_damage = strength or 5} -- test value
	end
	t[55].critical_damage = tail_strength or strength or 5 -- test value
	t[55].droppable = true
	t[55].droppable_shape = tail_shape
	return t
end

-- Every cell name in the collision shell of the stock uh-60a shape
-- (uh-60a_collision.edm, named in uh-60a.lods), with its id in Damage.lua (read
-- from ED's files).
local UH60A_SHELL_CELLS =
{
	{3, "COCKPIT"}, {4, "CABIN_LEFT_SIDE"}, {5, "CABIN_RIGHT_SIDE"},
	{9, "FUSELAGE_LEFT_SIDE"}, {10, "FUSELAGE_RIGHT_SIDE"}, {11, "ENGINE_L"},
	{12, "ENGINE_R"}, {45, "STABILIZER_L_OUT"}, {46, "STABILIZER_R_OUT"},
	{55, "TAIL"}, {56, "TAIL_LEFT_SIDE"}, {57, "TAIL_RIGHT_SIDE"}, {63, "ROTOR"},
	{82, "FUSELAGE_BOTTOM"},
}

-- Every cell name in the collision shell of the stock MI-24W shape
-- (mi-24v-collision.edm, named in MI-24W.lods) except PWD, with its id in
-- Damage.lua (read from ED's files). It has the three wheel cells 83-85.
local MI24W_SHELL_CELLS =
{
	{0, "NOSE_CENTER"}, {3, "COCKPIT"}, {4, "CABIN_LEFT_SIDE"}, {5, "CABIN_RIGHT_SIDE"},
	{7, "GUN"}, {9, "FUSELAGE_LEFT_SIDE"}, {10, "FUSELAGE_RIGHT_SIDE"},
	{11, "ENGINE_L"}, {12, "ENGINE_R"}, {23, "WING_L_OUT"}, {24, "WING_R_OUT"},
	{35, "WING_L_IN"}, {36, "WING_R_IN"}, {45, "STABILIZER_L_OUT"},
	{46, "STABILIZER_R_OUT"}, {55, "TAIL"}, {56, "TAIL_LEFT_SIDE"},
	{57, "TAIL_RIGHT_SIDE"}, {58, "TAIL_BOTTOM"}, {59, "NOSE_BOTTOM"},
	{64, "BLADE_1_IN"}, {67, "BLADE_2_IN"}, {70, "BLADE_3_IN"}, {73, "BLADE_4_IN"},
	{76, "BLADE_5_IN"}, {82, "FUSELAGE_BOTTOM"}, {83, "FRONT_WHEEL"},
	{84, "LEFT_WHEEL"}, {85, "RIGHT_WHEEL"},
}

-- MI24W_SHELL_CELLS plus cell 60, PWD, which the collision shell also has (read
-- from ED's files): every cell of the shell. Damage.lua defines damage_cells["PWD"] = 60 and marks it "Obsolete" (read from
-- ED's files).
local MI24W_FIXED_CELLS = {{60, "PWD"}}
for _, c in ipairs(MI24W_SHELL_CELLS) do
	MI24W_FIXED_CELLS[#MI24W_FIXED_CELLS + 1] = c
end

-- efm-probe-detach's damage table on the fixed cells, with draw argument 81 on
-- the TAIL cell (55), as ED's Mi-24P TAIL cell has (read from ED's files).
local FIXED_DETACH_DAMAGE = probe_damage(MI24W_FIXED_CELLS, "mi-24v-tail", 100, 0.5) -- test values: strong cells, a weak tail
FIXED_DETACH_DAMAGE[55].args = {81}

-- The vehicle types, all flown by efm_probe.dll. On the uh-60a shape, with posts
-- that name cells 83-85, which that shape's collision shell does not have, and
-- damage cells 0, 65 and 83-85, which it does not have either, the probe tips over
-- at every ground spawn: it rolls to about 0.71 rad within 2 s while the probe adds
-- no ground force, and every ed_fm_suspension_feedback call reports zeros [seen in
-- DCS 2.9.34.31370]. efm-probe-shell keeps the uh-60a shape and
-- names a cell of its collision shell and a position on each post, as ED's SA342
-- posts do (read from ED's files); it turns over within 10 s of a ground spawn
-- [seen in DCS 2.9.34.31370]. The default type, efm-probe, and efm-probe-wheels
-- fly a stock shape whose collision shell has the wheel cells 83-85 that their
-- posts name (read from ED's files), as ED's AH-64D posts name wheel cells (read
-- from ED's files); efm-probe-wheels holds a roll of 0.016 rad from 5 s after a
-- ground spawn, with load reported on the nose post only [seen in DCS
-- 2.9.34.31370]. efm-probe-shell, efm-probe-fixed and the types built on it
-- have a damage table of exactly their shell's cells; efm-probe,
-- efm-probe-wheels and efm-probe-detach lack PWD. With those
-- MI-24W cells, dcs.log reports "No property record for cell "PWD"" and "Corrupt
-- damage model" [seen in DCS 2.9.34.31370]. efm-probe-detach is efm-probe-wheels
-- with a damage table for a tail that fails first: every cell critical_damage 100
-- and the TAIL cell (55) 0.5, and life 100 in place of 10 (all test values), so a
-- small blast meant for the tail boom (7 m behind the probe, a test value,
-- [unverified]) may drop the tail before the probe dies. In probe-hot-detach the
-- TAIL cell went to 0 at the third blast and the probe lived [seen in DCS
-- 2.9.34.31370]; that the shape's tail detached is not in that log.
-- efm-probe-fixed is efm-probe with cell 60 (PWD) added to its damage table, and with a position
-- (pos, at main_gear_pos or nose_gear_pos) and its wheel cell
-- (collision_shell_name) on each post, as ED's SA342 posts do (read from ED's
-- files). dcs.log reports no damage-model error for it, its nose post alone
-- carries load (about a third of the weight) as on efm-probe, and a hot spawn
-- throws it up at 3.25 m/s by its nose post, as it does efm-probe [seen in DCS
-- 2.9.34.31370] (fixed-hot.log).
-- efm-probe-noshape is efm-probe-fixed with the cockpit scripts folder
-- Cockpit/ScriptsNoShape, whose mainpanel_init.lua names no cockpit shape;
-- entry.lua passes a variant's cockpit field to make_flyable. DCS spawns it,
-- dcs.log still names the Cockpit_Su-25T shape at its spawn, and its cockpit
-- draw call gets the same array of 1024 as efm-probe-fixed [seen in DCS
-- 2.9.34.31370] (fixtures/dcs/cockpit-noshape.log).
-- efm-probe-nowave is efm-probe-fixed whose rotor sound_name names the sdef
-- EfmProbeNoWave, whose wave names a file the mod does not ship. DCS spawns it
-- and dcs.log names the missing wave 3.56 s after the spawn ("can't load wave")
-- [seen in DCS 2.9.34.31370].
-- efm-probe-fixed-detach is efm-probe-fixed with efm-probe-detach's damage
-- table and life, cell 60 (PWD) included, and with args = {81} on the TAIL cell
-- (55), as ED's Mi-24P TAIL cell has (read from ED's files). When the TAIL cell
-- fails, DCS sets draw argument 81 to 1 and the shape's tail boom breaks off
-- [seen in DCS 2.9.34.31370] (fixtures/dcs/detach-fixed.log,
-- detach-fixed-tail.txt).
-- efm-probe-inertia is efm-probe-fixed with a fourth moment_of_inertia value of
-- 1000 (product_of_inertia, a test value); efm-probe-inertia-neg is
-- efm-probe-inertia with -500 (a test value); every other type sets 0. The EFM's
-- mass call carries only the three diagonal inertias [seen in DCS 2.9.33.31054
-- and 2.9.34.31370: every log in fixtures/dcs/], yet DCS's rotation used
-- efm-probe-inertia's fourth value, 1000, as the tensor entry -1000 between its
-- forward and up axes, and efm-probe-inertia-neg's, -500, as +500 [seen in DCS
-- 2.9.34.31370: one flight each, fixtures/dcs/air-inertia.log and
-- air-inertia-neg.log]; for other sizes and builds the entry is [unverified]. The
-- probe's inertia mode shows it in an air start.
-- Shape and wreck names are stock names in DCS's base install,
-- Bazar/World/Shapes (read from ED's files), not test values.
PROBE_VARIANTS =
{
	{
		name          = "efm-probe",
		display_name  = "EFM Probe",
		shape         = "MI-24W",
		wreck         = "mi-24w-oblomok",
		damage        = probe_damage(MI24W_SHELL_CELLS, "mi-24v-tail"),
		main_gear_pos = {-1.0, -1.0, 1.0}, -- test value, m
		nose_gear_pos = {3.0, -1.0, 0.0}, -- test value, m (nose wheel)
		suspension    =
		{
			probe_wheel(0, 1, 83), -- test value: nose wheel, draw args 0 and 1; cell 83, FRONT_WHEEL in the shell
			probe_wheel(5, 6, 84), -- test value: left wheel, draw args 5 and 6; cell 84, LEFT_WHEEL in the shell
			probe_wheel(3, 4, 85), -- test value: right wheel, draw args 3 and 4; cell 85, RIGHT_WHEEL in the shell
		},
	},
	{
		name          = "efm-probe-wheels",
		display_name  = "EFM Probe Wheels",
		shape         = "MI-24W",
		wreck         = "mi-24w-oblomok",
		damage        = probe_damage(MI24W_SHELL_CELLS, "mi-24v-tail"),
		main_gear_pos = {-1.0, -1.0, 1.0}, -- test value, m
		nose_gear_pos = {3.0, -1.0, 0.0}, -- test value, m (nose wheel)
		suspension    =
		{
			probe_wheel(0, 1, 83), -- test value: nose wheel, draw args 0 and 1; cell 83, FRONT_WHEEL in the shell
			probe_wheel(5, 6, 84), -- test value: left wheel, draw args 5 and 6; cell 84, LEFT_WHEEL in the shell
			probe_wheel(3, 4, 85), -- test value: right wheel, draw args 3 and 4; cell 85, RIGHT_WHEEL in the shell
		},
	},
	{
		name          = "efm-probe-shell",
		display_name  = "EFM Probe Shell",
		shape         = "uh-60a",
		wreck         = "uh-60a-oblomok",
		damage        = probe_damage(UH60A_SHELL_CELLS, "uh-60-tail"),
		main_gear_pos = {1.0, -1.0, 1.0}, -- test value, m
		nose_gear_pos = {-7.0, -1.0, 0.0}, -- test value, m (tail wheel)
		-- The shell has no wheel cell, so the posts name three of its cells, chosen by
		-- name: FUSELAGE_BOTTOM, CABIN_LEFT_SIDE and CABIN_RIGHT_SIDE, with their ids.
		-- Where each cell lies on the shape is [unverified]. pos repeats the gear
		-- positions above.
		suspension    =
		{
			probe_wheel(0, 1, 82, {collision_shell_name = "FUSELAGE_BOTTOM", pos = {-7.0, -1.0, 0.0}}), -- pos: test value, m
			probe_wheel(5, 6, 4, {collision_shell_name = "CABIN_LEFT_SIDE", pos = {1.0, -1.0, -1.0}}), -- pos: test value, m
			probe_wheel(3, 4, 5, {collision_shell_name = "CABIN_RIGHT_SIDE", pos = {1.0, -1.0, 1.0}}), -- pos: test value, m
		},
	},
	{
		name          = "efm-probe-fixed",
		display_name  = "EFM Probe Fixed",
		shape         = "MI-24W",
		wreck         = "mi-24w-oblomok",
		damage        = probe_damage(MI24W_FIXED_CELLS, "mi-24v-tail"),
		main_gear_pos = {-1.0, -1.0, 1.0}, -- test value, m
		nose_gear_pos = {3.0, -1.0, 0.0}, -- test value, m (nose wheel)
		-- pos repeats the gear positions above; the left wheel mirrors main_gear_pos.
		suspension    =
		{
			probe_wheel(0, 1, 83, {collision_shell_name = "FRONT_WHEEL", pos = {3.0, -1.0, 0.0}}), -- pos: test value, m
			probe_wheel(5, 6, 84, {collision_shell_name = "LEFT_WHEEL", pos = {-1.0, -1.0, -1.0}}), -- pos: test value, m
			probe_wheel(3, 4, 85, {collision_shell_name = "RIGHT_WHEEL", pos = {-1.0, -1.0, 1.0}}), -- pos: test value, m
		},
	},
	{
		name          = "efm-probe-noshape",
		display_name  = "EFM Probe No Shape",
		shape         = "MI-24W",
		wreck         = "mi-24w-oblomok",
		cockpit       = "/Cockpit/ScriptsNoShape/",
		damage        = probe_damage(MI24W_FIXED_CELLS, "mi-24v-tail"),
		main_gear_pos = {-1.0, -1.0, 1.0}, -- test value, m
		nose_gear_pos = {3.0, -1.0, 0.0}, -- test value, m (nose wheel)
		-- pos repeats the gear positions above; the left wheel mirrors main_gear_pos.
		suspension    =
		{
			probe_wheel(0, 1, 83, {collision_shell_name = "FRONT_WHEEL", pos = {3.0, -1.0, 0.0}}), -- pos: test value, m
			probe_wheel(5, 6, 84, {collision_shell_name = "LEFT_WHEEL", pos = {-1.0, -1.0, -1.0}}), -- pos: test value, m
			probe_wheel(3, 4, 85, {collision_shell_name = "RIGHT_WHEEL", pos = {-1.0, -1.0, 1.0}}), -- pos: test value, m
		},
	},
	{
		name          = "efm-probe-nowave",
		display_name  = "EFM Probe No Wave",
		shape         = "MI-24W",
		wreck         = "mi-24w-oblomok",
		sound_name    = "Aircrafts/Engines/EfmProbeNoWave",
		damage        = probe_damage(MI24W_FIXED_CELLS, "mi-24v-tail"),
		main_gear_pos = {-1.0, -1.0, 1.0}, -- test value, m
		nose_gear_pos = {3.0, -1.0, 0.0}, -- test value, m (nose wheel)
		-- pos repeats the gear positions above; the left wheel mirrors main_gear_pos.
		suspension    =
		{
			probe_wheel(0, 1, 83, {collision_shell_name = "FRONT_WHEEL", pos = {3.0, -1.0, 0.0}}), -- pos: test value, m
			probe_wheel(5, 6, 84, {collision_shell_name = "LEFT_WHEEL", pos = {-1.0, -1.0, -1.0}}), -- pos: test value, m
			probe_wheel(3, 4, 85, {collision_shell_name = "RIGHT_WHEEL", pos = {-1.0, -1.0, 1.0}}), -- pos: test value, m
		},
	},
	{
		name          = "efm-probe-inertia",
		display_name  = "EFM Probe Inertia",
		shape         = "MI-24W",
		wreck         = "mi-24w-oblomok",
		damage        = probe_damage(MI24W_FIXED_CELLS, "mi-24v-tail"),
		product_of_inertia = 1000.0, -- test value, kg m^2: the fourth moment_of_inertia value
		main_gear_pos = {-1.0, -1.0, 1.0}, -- test value, m
		nose_gear_pos = {3.0, -1.0, 0.0}, -- test value, m (nose wheel)
		-- pos repeats the gear positions above; the left wheel mirrors main_gear_pos.
		suspension    =
		{
			probe_wheel(0, 1, 83, {collision_shell_name = "FRONT_WHEEL", pos = {3.0, -1.0, 0.0}}), -- pos: test value, m
			probe_wheel(5, 6, 84, {collision_shell_name = "LEFT_WHEEL", pos = {-1.0, -1.0, -1.0}}), -- pos: test value, m
			probe_wheel(3, 4, 85, {collision_shell_name = "RIGHT_WHEEL", pos = {-1.0, -1.0, 1.0}}), -- pos: test value, m
		},
	},
	{
		name          = "efm-probe-inertia-neg",
		display_name  = "EFM Probe Inertia Neg",
		shape         = "MI-24W",
		wreck         = "mi-24w-oblomok",
		damage        = probe_damage(MI24W_FIXED_CELLS, "mi-24v-tail"),
		product_of_inertia = -500.0, -- test value, kg m^2: the fourth moment_of_inertia value
		main_gear_pos = {-1.0, -1.0, 1.0}, -- test value, m
		nose_gear_pos = {3.0, -1.0, 0.0}, -- test value, m (nose wheel)
		-- pos repeats the gear positions above; the left wheel mirrors main_gear_pos.
		suspension    =
		{
			probe_wheel(0, 1, 83, {collision_shell_name = "FRONT_WHEEL", pos = {3.0, -1.0, 0.0}}), -- pos: test value, m
			probe_wheel(5, 6, 84, {collision_shell_name = "LEFT_WHEEL", pos = {-1.0, -1.0, -1.0}}), -- pos: test value, m
			probe_wheel(3, 4, 85, {collision_shell_name = "RIGHT_WHEEL", pos = {-1.0, -1.0, 1.0}}), -- pos: test value, m
		},
	},
	{
		name          = "efm-probe-detach",
		display_name  = "EFM Probe Detach",
		shape         = "MI-24W",
		wreck         = "mi-24w-oblomok",
		damage        = probe_damage(MI24W_SHELL_CELLS, "mi-24v-tail", 100, 0.5), -- test values: strong cells, a weak tail
		life          = 100, -- test value
		main_gear_pos = {-1.0, -1.0, 1.0}, -- test value, m
		nose_gear_pos = {3.0, -1.0, 0.0}, -- test value, m (nose wheel)
		suspension    =
		{
			probe_wheel(0, 1, 83), -- test value: nose wheel, draw args 0 and 1; cell 83, FRONT_WHEEL in the shell
			probe_wheel(5, 6, 84), -- test value: left wheel, draw args 5 and 6; cell 84, LEFT_WHEEL in the shell
			probe_wheel(3, 4, 85), -- test value: right wheel, draw args 3 and 4; cell 85, RIGHT_WHEEL in the shell
		},
	},
	{
		name          = "efm-probe-fixed-detach",
		display_name  = "EFM Probe Fixed Detach",
		shape         = "MI-24W",
		wreck         = "mi-24w-oblomok",
		damage        = FIXED_DETACH_DAMAGE,
		life          = 100, -- test value
		main_gear_pos = {-1.0, -1.0, 1.0}, -- test value, m
		nose_gear_pos = {3.0, -1.0, 0.0}, -- test value, m (nose wheel)
		-- pos repeats the gear positions above; the left wheel mirrors main_gear_pos.
		suspension    =
		{
			probe_wheel(0, 1, 83, {collision_shell_name = "FRONT_WHEEL", pos = {3.0, -1.0, 0.0}}), -- pos: test value, m
			probe_wheel(5, 6, 84, {collision_shell_name = "LEFT_WHEEL", pos = {-1.0, -1.0, -1.0}}), -- pos: test value, m
			probe_wheel(3, 4, 85, {collision_shell_name = "RIGHT_WHEEL", pos = {-1.0, -1.0, 1.0}}), -- pos: test value, m
		},
	},
}

-- Adds one variant to DCS's unit database and returns the EFM table make_flyable
-- takes. entry.lua adds its first two items, the plugin id and the DLL name, as
-- ED's entry.lua files do.
local function add_probe(v)
	local fm =
	{
		center_of_mass    = {0.0, 0.0, 0.0}, -- test value, m
		moment_of_inertia = {2000.0, 10000.0, 10000.0, v.product_of_inertia or 0.0}, -- test values, kg m^2: forward, up and right axes, then the variant's fourth value
		suspension        = v.suspension,
	}

	local probe =
	{
		Name        = v.name,
		DisplayName = _(v.display_name),
		Shape       = v.shape,
		WorldID     = WSTYPE_PLACEHOLDER,

		shape_table_data =
		{
			{
				file     = v.shape,
				username = v.name,
				index    = WSTYPE_PLACEHOLDER,
				life     = v.life or 10, -- test value
				vis      = 3, -- test value
				desrt    = v.wreck,
				fire     = {300, 2}, -- test value: seconds, meters
			},
		},

		mapclasskey = "P0091000021", -- ED's map symbol for helicopters [unverified]; not a test value
		attribute   = {wsType_Air, wsType_Helicopter, wsType_Battleplane, WSTYPE_PLACEHOLDER, "Transport helicopters"},
		Categories  = {},

		-- Sizes and masses.
		length         = 10.0, -- test value, m
		height         = 3.0, -- test value, m
		rotor_height   = 2.5, -- test value, m
		rotor_diameter = 10.0, -- test value, m
		blades_number  = 4, -- test value
		blade_area     = 1.0, -- test value, m^2
		blade_chord    = 0.3, -- test value, m
		rotor_RPM      = 400, -- test value, rpm
		rotor_MOI      = 1000, -- test value, kg m^2
		-- The rotor and engine sounds, in the form of ED's SA342 and OH-58D definitions:
		-- each names Sounds/sdef/<name>.sdef of the mod (read from ED's files).
		-- DCS reads the rotor sdef at the spawn: it logs a rotor wave it cannot
		-- load (efm-probe-nowave) [seen in DCS 2.9.34.31370]. That it reads the
		-- engine sdef, and which parameters drive either sound, is [unverified].
		-- A variant's sound_name field names its own rotor sound.
		sound_name     = v.sound_name or "Aircrafts/Engines/EfmProbeRotor",
		rotor_pos      = {0.0, 2.0, 0.0}, -- test value, m
		engines_count  = 1, -- test value
		thrust_correction = 1.0, -- test value
		fuselage_area  = 2.0, -- test value, m^2
		centering      = 0.0, -- test value
		tail_pos       = {-6.0, 1.0, 0.0}, -- test value, m
		tail_fin_area  = 1.0, -- test value, m^2
		tail_stab_area = 1.0, -- test value, m^2
		M_empty        = 1000, -- test value, kg
		M_nominal      = 1200, -- test value, kg
		M_max          = 1500, -- test value, kg
		M_fuel_max     = 200, -- test value, kg
		V_max          = 200, -- test value, km/h
		V_max_cruise   = 150, -- test value, km/h
		Vy_max         = 10, -- test value, m/s
		Vy_land_max    = 10, -- test value, m/s
		Ny_max         = 3, -- test value
		H_max          = 4000, -- test value, m
		H_stat_max     = 3000, -- test value, m
		H_stat_max_L   = 3000, -- test value, m
		H_din_one_eng  = 4000, -- test value, m
		H_din_two_eng  = 4000, -- test value, m
		range          = 400, -- test value, km
		flight_time_typical = 100, -- test value, min
		flight_time_maximum = 150, -- test value, min
		main_gear_pos  = v.main_gear_pos,
		nose_gear_pos  = v.nose_gear_pos,
		lead_stock_main    = 0.0, -- test value
		lead_stock_support = 0.0, -- test value
		scheme         = 0, -- test value
		fire_rate      = 600, -- test value
		RCS            = 3, -- test value
		IR_emission_coeff = 0.2, -- test value
		crew_size      = 1, -- test value
		Rate           = 20, -- test value; DCS's unit database refuses a unit without Rate [seen in DCS 2.9.33]

		engines_nozzles =
		{
			{
				pos           = {-1.0, 1.5, 0.0}, -- test value, m
				orientation   = {0.0, 0.0, 0.0}, -- test value
				diameter      = 1.0, -- test value, m
				engine_number = 1, -- test value
			},
		},

		crew_members =
		{
			{
				ejection_seat_name = 0, -- test value
				drop_canopy_name   = 0, -- test value
				pos                = {2.0, 0.5, 0.5}, -- test value, m
				can_be_playable    = true,
				role               = "pilot",
				role_display_name  = _("Pilot"),
			},
		},

		engine_data =
		{
			power_take_off = 500, -- test value, kW
			power_max      = 500, -- test value, kW
			power_WEP      = 500, -- test value, kW
			power_TH_k     =
			{
				{0, 0, 500}, -- test value
				{0, 0, 500}, -- test value
				{0, 0, 500}, -- test value
				{0, 0, 500}, -- test value
			},
			SFC_k          = {0, 0, 0.5}, -- test value
			power_RPM_k    = {0, 0, 1}, -- test value
			power_RPM_min  = 10, -- test value
			sound_name     = "Aircrafts/Engines/EfmProbeEngine",
		},

		HumanRadio =
		{
			frequency    = 124.0, -- test value, MHz
			editable     = true,
			minFrequency = 100.0, -- test value, MHz
			maxFrequency = 400.0, -- test value, MHz
			modulation   = MODULATION_AM,
		},

		CanopyGeometry = makeHelicopterCanopyGeometry(LOOK_AVERAGE, LOOK_AVERAGE, LOOK_AVERAGE),
		Guns           = {},
		Pylons         = {},
		Tasks          = {aircraft_task(Transport)},
		DefaultTask    = aircraft_task(Transport),
		Damage         = v.damage,

		input_profile_entry = "efm-probe",
	}

	add_aircraft(probe)
	return fm
end

for _, v in ipairs(PROBE_VARIANTS) do
	v.fm = add_probe(v)
end
