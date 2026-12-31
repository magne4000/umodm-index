using fomm.Scripting;

class Script : SkyrimBaseScript {
	public static bool OnActivate() {
		if (!ScriptExtenderPresent())
			MessageBox("It needs SKSE.");
		PerformBasicInstall();
		return true;
	}
}
