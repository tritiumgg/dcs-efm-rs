-- The probe mod: a placeholder helicopter that loads efm_probe.dll as its EFM, so
-- DCS's calls to an EFM can be recorded. It is not an aircraft: its values are made-up
-- test values.
--
-- The format follows ED's own entry.lua files in the DCS install (read from ED's files) [unverified].

local self_ID = "EFM Probe by tritiumgg"

declare_plugin(self_ID,
{
	installed     = true,
	dirName       = current_mod_path,
	displayName   = _("EFM Probe"),
	shortName     = "EFM Probe",
	fileMenuName  = _("EFM Probe"),
	developerName = "tritiumgg",
	version       = "0.3.0",
	state         = "installed",
	info          = _("A placeholder helicopter that logs every call DCS makes to its EFM. Test values only; not an aircraft."),

	-- Loads bin/efm_probe.dll [seen in DCS 2.9.33].
	binaries =
	{
		"efm_probe",
	},

	InputProfiles =
	{
		["efm-probe"] = current_mod_path .. "/Input/efm-probe",
	},
})

-- Mounts the mod's Sounds folder, so the sound names in probe_vehicle.lua resolve
-- to its sdef files, as other modules' entry.lua files do (read from ED's files).
-- With this call, DCS reads the rotor sdef that efm-probe-nowave names
-- [seen in DCS 2.9.34.31370]. Whether DCS mounts it without this call is
-- [unverified].
mount_vfs_sound_path(current_mod_path .. "/Sounds")

dofile(current_mod_path .. "/probe_vehicle.lua")

-- make_flyable(type name, cockpit scripts folder, {plugin id, EFM DLL name, ...},
-- radio menu): the third argument names efm_probe as the vehicle's EFM [seen in DCS 2.9.33].
-- Each vehicle type in PROBE_VARIANTS is flown by the same DLL [seen in DCS
-- 2.9.34.31370: three types in one session]. A type's cockpit field names its own
-- cockpit scripts folder; every other type uses Cockpit/Scripts.
for _, v in ipairs(PROBE_VARIANTS) do
	v.fm[1] = self_ID
	v.fm[2] = "efm_probe"
	make_flyable(v.name, current_mod_path .. (v.cockpit or "/Cockpit/Scripts/"), v.fm, current_mod_path .. "/comm.lua")
end

plugin_done()
