-- The probe vehicle: a placeholder helicopter drawn with a stock DCS shape. Every
-- number here is a made-up round test value, not data of any aircraft. The field
-- names follow ED's own aircraft definitions in the DCS install (read from ED's files) [unverified].

-- Stock shape in DCS's shared shapes folder; no model ships with this mod. DCS draws it for the probe [seen in DCS 2.9.33].
local SHAPE = "uh-60a" -- a stock shape name; its digits are part of the name, not a test value

-- One wheel of the suspension table DCS passes to the EFM's ground model [unverified].
-- damage_element links the post to a damage cell id, as in ED's helicopter
-- suspension tables, FM/Config.lua of the OH-58D, SA342 and AH-64D (read from ED's
-- files) [unverified].
local function probe_wheel(arg_post, arg_amortizer, damage_element, static_force)
	return {
		amortizer_min_length                 = 0.0, -- test value
		amortizer_max_length                 = 0.3, -- test value
		amortizer_basic_length               = 0.3, -- test value
		amortizer_spring_force_factor        = 1000000.0, -- test value
		amortizer_spring_force_factor_rate   = 2.0, -- test value
		amortizer_static_force               = static_force,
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
end

-- Damage cells, in the numeric form of ED's Ka-50 and SA342 definitions:
-- [cell id] = {critical_damage = n, ...}. The ids are DCS's own, from damage_cells in
-- DCS's Scripts/Aircrafts/_Common/Damage.lua (read from ED's files) [unverified].
-- ED's OH-58D blade cells declare droppable = true and droppable_shape (read from
-- ED's files); that a failed cell then drops that shape, and that DCS drops the
-- stock "uh-60-tail" shape from the probe, are [unverified].
local PROBE_DAMAGE =
{
	[0]  = {critical_damage = 5}, -- NOSE_CENTER; test value
	[3]  = {critical_damage = 5}, -- COCKPIT; test value
	[9]  = {critical_damage = 5}, -- FUSELAGE_LEFT_SIDE; test value
	[11] = {critical_damage = 5}, -- ENGINE_L; test value
	[55] = {critical_damage = 5, droppable = true, droppable_shape = "uh-60-tail"}, -- TAIL; test value; a stock shape name, not a test value
	[63] = {critical_damage = 5}, -- ROTOR; test value
	[65] = {critical_damage = 5}, -- BLADE_1_CENTER; test value
	[83] = {critical_damage = 5}, -- WHEEL_F; test value
	[84] = {critical_damage = 5}, -- WHEEL_L; test value
	[85] = {critical_damage = 5}, -- WHEEL_R; test value
}

-- The post variants, one vehicle type each, all flown by efm_probe.dll. The probe
-- rolls 28 to 42 degrees within 2 s of a ground spawn with the default posts, while
-- it adds no ground force [seen in DCS 2.9.33.31054: fixtures/dcs/hot.log, cold.log,
-- hot-lift.log]. Variants A and B change the posts to find a set on which it stays
-- level. Which fields place the posts is [unverified]; B moves main_gear_pos.
-- The probe's mass is 1000 kg [seen in DCS 2.9.33.31054: set_current_mass_state in
-- fixtures/dcs/hot.log], so A's static force per post is about a third of its weight.
PROBE_VARIANTS =
{
	{
		name          = "efm-probe",
		display_name  = "EFM Probe",
		static_force  = 10000.0, -- test value, N per post
		main_gear_pos = {1.0, -1.0, 1.0}, -- test value, m
	},
	{
		name          = "efm-probe-a",
		display_name  = "EFM Probe A",
		static_force  = 3000.0, -- test value, N per post
		main_gear_pos = {1.0, -1.0, 1.0}, -- test value, m
	},
	{
		name          = "efm-probe-b",
		display_name  = "EFM Probe B",
		static_force  = 3000.0, -- test value, N per post
		main_gear_pos = {1.0, -1.0, 2.0}, -- test value, m
	},
}

-- Adds one variant to DCS's unit database and returns the EFM table make_flyable
-- takes. entry.lua adds its first two items, the plugin id and the DLL name, as
-- ED's entry.lua files do.
local function add_probe(v)
	local fm =
	{
		center_of_mass    = {0.0, 0.0, 0.0}, -- test value, m
		moment_of_inertia = {2000.0, 10000.0, 10000.0, 0.0}, -- test value, kg m^2: Ixx, Iyy, Izz, Ixy
		suspension        =
		{
			probe_wheel(0, 1, 83, v.static_force), -- test value: tail wheel, draw args 0 and 1; cell 83 is DCS's WHEEL_F
			probe_wheel(5, 6, 84, v.static_force), -- test value: left wheel, draw args 5 and 6; cell 84 is DCS's WHEEL_L
			probe_wheel(3, 4, 85, v.static_force), -- test value: right wheel, draw args 3 and 4; cell 85 is DCS's WHEEL_R
		},
	}

	local probe =
	{
		Name        = v.name,
		DisplayName = _(v.display_name),
		Shape       = SHAPE,
		WorldID     = WSTYPE_PLACEHOLDER,

		shape_table_data =
		{
			{
				file     = SHAPE,
				username = v.name,
				index    = WSTYPE_PLACEHOLDER,
				life     = 10, -- test value
				vis      = 3, -- test value
				desrt    = "uh-60a-oblomok", -- the stock wreck shape name; not a test value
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
		-- each names Sounds/sdef/<name>.sdef of the mod (read from ED's files)
		-- [unverified]. Which parameters DCS reads to drive them is [unverified].
		sound_name     = "Aircrafts/Engines/EfmProbeRotor",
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
		nose_gear_pos  = {-7.0, -1.0, 0.0}, -- test value, m (tail wheel)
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
		Damage         = PROBE_DAMAGE,

		input_profile_entry = "efm-probe",
	}

	add_aircraft(probe)
	return fm
end

for _, v in ipairs(PROBE_VARIANTS) do
	v.fm = add_probe(v)
end
