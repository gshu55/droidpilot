// Run with Node and a local Android SDK/JDK. The APK is exclusively a native-window test fixture.
import { execFileSync } from "node:child_process";
import { randomBytes } from "node:crypto";
import { mkdirSync, mkdtempSync, readdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const src = path.dirname(fileURLToPath(import.meta.url));
const out = path.resolve(src, "../../../target/gesture-check");
const sdk = process.env.ANDROID_HOME || process.env.ANDROID_SDK_ROOT;
if (!sdk) throw new Error("Set ANDROID_HOME to the Android SDK directory");
const latest = dir => readdirSync(dir, { withFileTypes: true })
    .filter(e => e.isDirectory() && /\d$/.test(e.name))
    .map(e => e.name).sort((a, b) => b.localeCompare(a, "en", { numeric: true }))[0];
const buildTools = path.join(sdk, "build-tools", latest(path.join(sdk, "build-tools")));
const android = path.join(sdk, "platforms", latest(path.join(sdk, "platforms")), "android.jar");
const executable = name => path.join(buildTools, process.platform === "win32" ? name + ".exe" : name);
const work = mkdtempSync(path.join(tmpdir(), "droidpilot-gesture-"));
const env = { ...process.env, PROBE_KEY_PASS: randomBytes(16).toString("hex") };
const run = (file, args) => execFileSync(file, args, { cwd: work, env, stdio: "inherit", windowsHide: true });
try {
    mkdirSync(out, { recursive: true });
    mkdirSync(path.join(work, "classes"));
    mkdirSync(path.join(work, "dex"));
    run("javac", ["--release", "8", "-encoding", "UTF-8", "-classpath", android, "-d", "classes", path.join(src, "Probe.java")]);
    run("jar", ["cf", "classes.jar", "-C", "classes", "."]);
    run("java", ["-cp", path.join(buildTools, "lib/d8.jar"), "com.android.tools.r8.D8", "--min-api", "24", "--lib", android, "--output", "dex", "classes.jar"]);
    run(executable("aapt2"), ["link", "-I", android, "--manifest", path.join(src, "AndroidManifest.xml"), "-o", "unsigned.apk"]);
    run("jar", ["uf", "unsigned.apk", "-C", "dex", "classes.dex"]);
    run(executable("zipalign"), ["-f", "4", "unsigned.apk", "aligned.apk"]);
    run("keytool", ["-genkeypair", "-keystore", "probe.p12", "-storepass:env", "PROBE_KEY_PASS", "-alias", "probe", "-keyalg", "RSA", "-dname", "CN=DroidPilot Gesture Test"]);
    const output = path.join(out, "gesture-probe.apk");
    run("java", ["-jar", path.join(buildTools, "lib/apksigner.jar"), "sign", "--ks", "probe.p12", "--ks-pass", "env:PROBE_KEY_PASS", "--out", output, "aligned.apk"]);
    console.log(output);
} finally {
    rmSync(work, { recursive: true, force: true });
}
