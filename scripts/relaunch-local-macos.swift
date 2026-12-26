// Called by the install_local example. Keep the specific running process across the
// directory exchange: looking it up by bundle id afterwards could quit another copy.
import AppKit

func fail(_ message: String) -> Never {
    FileHandle.standardError.write(Data((message + "\n").utf8))
    exit(1)
}
let bundle = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)
let target = bundle.resolvingSymlinksInPath().path
// macOS can keep an application marked running while its host is alive. As in
// start_after_exit, signal 0 only tests for the existence of the GUI process.
func alive(_ pid: pid_t) -> Bool {
    pid > 0 && (kill(pid, 0) == 0 || errno != ESRCH)
}
let candidates = NSRunningApplication.runningApplications(withBundleIdentifier: "page.fibo.app")
    .filter { alive($0.processIdentifier) && $0.bundleURL?.resolvingSymlinksInPath().path == target }
guard candidates.count == 1, let old = candidates.first else {
    fail("Expected exactly one running Fibo at \(bundle.path)")
}
let oldPID = old.processIdentifier
print(oldPID)
fflush(stdout)
// EOF (failed verification or exchange) must leave the running app alone.
guard readLine() == "relaunch" else { exit(1) }
guard alive(oldPID), !old.isTerminated, old.terminate() else { fail("Fibo declined to quit") }
let deadline = Date().addingTimeInterval(25)
while alive(oldPID) {
    if Date() > deadline { fail("Fibo did not quit in time") }
    RunLoop.current.run(until: Date().addingTimeInterval(0.1))
}
let config = NSWorkspace.OpenConfiguration()
config.createsNewApplicationInstance = true
config.activates = false
// Preserve the isolated home when checking signed copies. Never inherit the shell's
// agent, hook or runtime environment into a Launch Services application.
config.environment = ["HOME": ProcessInfo.processInfo.environment["HOME"]!]
NSWorkspace.shared.openApplication(at: bundle, configuration: config) { app, error in
    guard let app, app.bundleURL?.resolvingSymlinksInPath().path == target else {
        fail(error?.localizedDescription ?? "Could not launch the installed app")
    }
    print(app.processIdentifier)
    exit(0)
}
RunLoop.current.run(until: Date().addingTimeInterval(45))
fail("Timed out reopening Fibo")
