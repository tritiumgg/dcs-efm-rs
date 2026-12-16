-- DCS's common joystick commands plus the four standard helicopter axes, bound as in
-- ED's UH-1H and Ka-50 joystick profiles [unverified], and the throttle axis as in
-- ED's Ka-50 III profile, with no default device [unverified].
local res = external_profile("Config/Input/Aircrafts/common_joystick_binding.lua")

join(res.axisCommands, {
	{combos = defaultDeviceAssignmentFor("roll"),   action = iCommandPlaneRoll,       name = _('Flight Control Cyclic Roll')},
	{combos = defaultDeviceAssignmentFor("pitch"),  action = iCommandPlanePitch,      name = _('Flight Control Cyclic Pitch')},
	{combos = defaultDeviceAssignmentFor("rudder"), action = iCommandPlaneRudder,     name = _('Flight Control Rudder')},
	{combos = defaultDeviceAssignmentFor("thrust"), action = iCommandPlaneCollective, name = _('Flight Control Collective')},
	{action = iCommandPlaneThrustCommon, name = _('Throttle')},
})

return res
