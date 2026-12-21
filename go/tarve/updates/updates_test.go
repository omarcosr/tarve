package updates

import (
	"bytes"
	"compress/gzip"
	"crypto/ed25519"
	"crypto/rand"
	"crypto/sha256"
	"crypto/x509"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	mrand "math/rand/v2"
	"net/http"
	"net/http/httptest"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"runtime"
	"slices"
	"sort"
	"strconv"
	"strings"
	"sync"
	"testing"
	"time"
)

// TestMain doubles as the app of the end-to-end update test (a copy of this test binary with a
// version appended, started with TARVE_GO_UPDATE_APP=1), a helper process that app starts, a start
// that launches a watchdog (arguments: the executable, the directory, the app's arguments) and
// exits, and the processes of the confirmation test.
func TestMain(m *testing.M) {
	switch os.Getenv("TARVE_GO_UPDATE_APP") {
	case "1":
		updateTestApp()
		return
	case "sleep":
		time.Sleep(time.Hour)
		return
	case "launch":
		os.Setenv("TARVE_GO_UPDATE_APP", "1")
		if err := launchWatchdog(os.Args[1], os.Args[3:], os.Args[2]); err != nil {
			fmt.Fprintln(os.Stderr, err)
			os.Exit(1)
		}
		return
	case "confirm":
		self, _ := os.Executable()
		child := exec.Command(self)
		child.Env = append(os.Environ(), "TARVE_GO_UPDATE_APP=confirm-child")
		out, _ := child.Output()
		_, inherited := os.LookupEnv(updateTrialEnv)
		fmt.Println(strings.TrimSpace(string(out)), inherited, ConfirmUpdate(), ConfirmUpdate())
		return
	case "confirm-child":
		fmt.Println(ConfirmUpdate())
		return
	}
	os.Exit(m.Run())
}

func updateTestApp() {
	args := os.Args[1:]
	log, url, publicKey, timeout := args[0], args[1], args[2], args[3]
	executable, _ := os.Executable()
	data, _ := os.ReadFile(executable)
	version := strings.TrimSpace(string(data[len(data)-16:]))
	appendLog := func(text string) {
		file, _ := os.OpenFile(log, os.O_APPEND|os.O_WRONLY|os.O_CREATE, 0o644)
		file.WriteString(text + "\n")
		file.Close()
	}
	appendLog(version)
	switch version {
	case "1.0.2":
		os.Exit(3)
	case "1.0.3":
		// A hung release with a helper process of its own in a session of its own (Linux), which also keeps the executable in use.
		helper := exec.Command(executable)
		helper.Env = append(os.Environ(), "TARVE_GO_UPDATE_APP=sleep")
		helper.SysProcAttr = ownSession()
		helper.Start()
		pids, _ := json.Marshal([]int{os.Getpid(), helper.Process.Pid})
		os.WriteFile(log+".pids", pids, 0o644)
		time.Sleep(time.Hour)
	}
	ConfirmUpdate()
	update, err := CheckForUpdate(CheckForUpdateOptions{URL: url, PublicKey: publicKey, CurrentVersion: version, Name: "Rollback"})
	if err != nil {
		appendLog("error " + err.Error())
		os.Exit(1)
	}
	if update == nil {
		appendLog("current")
		return
	}
	file, err := DownloadUpdate(update, DownloadUpdateOptions{})
	if err == nil {
		ms, _ := strconv.Atoi(timeout)
		err = InstallUpdate(file, InstallUpdateOptions{Args: args, Rollback: true, RollbackTimeout: time.Duration(ms) * time.Millisecond})
	}
	appendLog("error " + err.Error())
	os.Exit(1)
}

func TestCompareVersions(t *testing.T) {
	for _, c := range []struct {
		a, b string
		want int
	}{
		{"1.2.0", "1.10.0", -1}, {"v2.0.0", "2.0", 0}, {"1.0.0-beta.2", "1.0.0-beta.10", -1},
		{"1.0.0", "1.0.0-rc.1", 1}, {"1.0.0+build.2", "1.0.0+build.1", 0}, {"1.0.0-alpha", "1.0.0-beta", -1},
	} {
		if got := CompareVersions(c.a, c.b); got != c.want {
			t.Errorf("CompareVersions(%q, %q) = %d, want %d", c.a, c.b, got, c.want)
		}
	}
	for _, ok := range []string{"1", "1.2.3", "v1.2", "1.0.0-beta.1+sha.5"} {
		if !IsValidVersion(ok) {
			t.Errorf("%q should be valid", ok)
		}
	}
	for _, bad := range []string{"", "latest", "1..2", "1.2.3.4.5", "1.0.0-", "../1.0"} {
		if IsValidVersion(bad) {
			t.Errorf("%q should be invalid", bad)
		}
	}
}

// updateKeys is an Ed25519 key pair as `tarve keygen` writes it: base64 PKCS#8 and raw base64.
func updateKeys(t *testing.T) (private, public string) {
	pub, priv, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	der, err := x509.MarshalPKCS8PrivateKey(priv)
	if err != nil {
		t.Fatal(err)
	}
	return base64.StdEncoding.EncodeToString(der), base64.StdEncoding.EncodeToString(pub)
}

// tarveRelease runs `tarve release` (packages/core/updates-build.ts) through bun, as an app's release pipeline does.
func tarveRelease(t *testing.T, key, out, name, version, artifact, earlier string) {
	t.Helper()
	bun, err := exec.LookPath("bun")
	if err != nil {
		t.Skipf("bun unavailable: %v", err)
	}
	root, _ := filepath.Abs("../../..")
	script := filepath.Join(t.TempDir(), "release.ts")
	source := filepath.ToSlash(filepath.Join(root, "packages", "core", "updates-build.ts"))
	os.WriteFile(script, []byte(fmt.Sprintf(`import { release } from %q;
const [key, out, name, version, platform, artifact, earlier] = process.argv.slice(2);
release({ version, name, artifacts: [platform + "=" + artifact], deltas: earlier ? [platform + "=" + earlier] : [], privateKey: key, outDir: out });
`, source)), 0o644)
	command := exec.Command(bun, script, key, out, name, version, UpdatePlatform(), artifact, earlier)
	command.Stderr = os.Stderr
	if err := command.Run(); err != nil {
		t.Fatalf("tarve release failed: %v", err)
	}
}

func nativeMagic() []byte {
	switch runtime.GOOS {
	case "windows":
		return []byte("MZ")
	case "darwin":
		return []byte{0xcf, 0xfa, 0xed, 0xfe}
	}
	return []byte("\x7fELF")
}

func noiseBytes(n int, seed uint64) []byte {
	source := mrand.New(mrand.NewPCG(seed, seed))
	out := make([]byte, n)
	for i := range out {
		out[i] = byte(source.Uint32())
	}
	return out
}

func digest(data []byte) string {
	sum := sha256.Sum256(data)
	return hex.EncodeToString(sum[:])
}

// recordingServer serves dir and records the files asked for.
func recordingServer(t *testing.T, dir string) (*httptest.Server, func() []string) {
	var mu sync.Mutex
	var asked []string
	files := http.FileServer(http.Dir(dir))
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		mu.Lock()
		asked = append(asked, strings.TrimPrefix(r.URL.Path, "/"))
		mu.Unlock()
		files.ServeHTTP(w, r)
	}))
	t.Cleanup(server.Close)
	return server, func() []string {
		mu.Lock()
		defer mu.Unlock()
		out := asked
		asked = nil
		return out
	}
}

func TestUpdatesFromTarveRelease(t *testing.T) {
	dir := t.TempDir()
	runtimeBytes := noiseBytes(300_000, 1)
	older := bytes.Join([][]byte{nativeMagic(), []byte("v1"), runtimeBytes[:100_000], noiseBytes(2_000, 2), runtimeBytes[100_000:]}, nil)
	newer := bytes.Join([][]byte{nativeMagic(), []byte("v2"), noiseBytes(700, 3), runtimeBytes[:100_000], noiseBytes(2_000, 4), runtimeBytes[100_000:], noiseBytes(5_000, 5)}, nil)
	earlier, artifact, installed := filepath.Join(dir, "earlier.bin"), filepath.Join(dir, "Delta.bin"), filepath.Join(dir, "installed.bin")
	os.WriteFile(earlier, older, 0o755)
	os.WriteFile(artifact, newer, 0o755)
	os.WriteFile(installed, older, 0o755)
	private, public := updateKeys(t)
	out := filepath.Join(dir, "out")
	tarveRelease(t, private, out, "Delta", "2.0.0", artifact, earlier)
	server, asked := recordingServer(t, out)
	options := CheckForUpdateOptions{URL: server.URL + "/latest.json", PublicKey: public, CurrentVersion: "1.0.0", Name: "Delta", Executable: installed}

	update, err := CheckForUpdate(options)
	if err != nil || update == nil {
		t.Fatalf("CheckForUpdate = %v, %v", update, err)
	}
	if len(update.Deltas) != 1 || update.Deltas[0].From != digest(older) || update.Deltas[0].Size*20 > int64(len(newer)) {
		t.Fatalf("deltas = %+v", update.Deltas)
	}
	deltaName := strings.TrimPrefix(update.Deltas[0].URL, server.URL+"/")
	asked()
	path, err := DownloadUpdate(update, DownloadUpdateOptions{Executable: installed, Path: filepath.Join(dir, "download")})
	if err != nil {
		t.Fatal(err)
	}
	if got, _ := os.ReadFile(path); !bytes.Equal(got, newer) {
		t.Fatal("the delta did not rebuild the new build")
	}
	if got := asked(); len(got) != 1 || got[0] != deltaName {
		t.Fatalf("asked for %v, want only the delta %s", got, deltaName)
	}

	// A tampered delta falls back to the whole executable.
	good, _ := os.ReadFile(filepath.Join(out, deltaName))
	bad := append([]byte(nil), good...)
	for i := len(bad) - 8; i < len(bad); i++ {
		bad[i] = 1
	}
	os.WriteFile(filepath.Join(out, deltaName), bad, 0o644)
	path, err = DownloadUpdate(update, DownloadUpdateOptions{Executable: installed, Path: filepath.Join(dir, "download2")})
	if err != nil {
		t.Fatal(err)
	}
	if got, _ := os.ReadFile(path); !bytes.Equal(got, newer) {
		t.Fatal("the fallback download is not the new build")
	}
	if got := asked(); len(got) != 2 || got[0] != deltaName || !strings.HasPrefix(got[1], "Delta-2.0.0-") {
		t.Fatalf("asked for %v, want the delta then the executable", got)
	}
	if _, err := os.Stat(path + ".delta"); !os.IsNotExist(err) {
		t.Fatal("the bad delta was left behind")
	}

	// Every build rolled back on this machine is not offered again, though another was rolled back after it.
	os.WriteFile(installed+".update-bad", []byte(digest(newer)+"\n"+digest(older)+"\n"), 0o644)
	if update, err := CheckForUpdate(options); err != nil || update != nil {
		t.Fatalf("a rolled-back build was offered again: %v, %v", update, err)
	}
	os.Remove(installed + ".update-bad")

	// Tampering with the signed manifest is refused.
	raw, _ := os.ReadFile(filepath.Join(out, "latest.json"))
	var signed SignedUpdateManifest
	json.Unmarshal(raw, &signed)
	signed.Payload = strings.Replace(signed.Payload, "2.0.0", "9.0.0", 1)
	if _, err := VerifyUpdateManifest(signed, public); err == nil || !strings.Contains(err.Error(), "signature") {
		t.Fatalf("a tampered manifest verified: %v", err)
	}
}

func TestUpdateURLsMustBeHTTPSOutsideLoopback(t *testing.T) {
	for _, ok := range []string{"https://example.com/latest.json", "http://127.0.0.1:8080/latest.json", "http://127.1.2.3/x", "http://LOCALHOST/x", "http://[::1]:9/x"} {
		if _, err := assertUpdateURL(ok, false); err != nil {
			t.Errorf("%s refused: %v", ok, err)
		}
	}
	for _, bad := range []string{"http://127.evil.example.com/x", "http://127.0.0.1.evil.example/x", "http://127.0.0/x", "http://example.com/x", "ftp://127.0.0.1/x"} {
		if _, err := assertUpdateURL(bad, false); err == nil {
			t.Errorf("%s accepted", bad)
		}
	}
}

func TestInstallUpdateRollbackNeedsARestartAndAValidTrialTime(t *testing.T) {
	dir := t.TempDir()
	installed, file := filepath.Join(dir, "App"), filepath.Join(dir, "new")
	os.WriteFile(installed, append(nativeMagic(), "old"...), 0o755)
	os.WriteFile(file, append(nativeMagic(), "new"...), 0o755)
	err := InstallUpdate(file, InstallUpdateOptions{Executable: installed, NoRestart: true, Rollback: true})
	if err == nil || !strings.Contains(err.Error(), "NoRestart") {
		t.Fatalf("err = %v", err)
	}
	for _, timeout := range []time.Duration{-time.Second, 500 * time.Microsecond, 1500 * time.Microsecond} {
		err := InstallUpdate(file, InstallUpdateOptions{Executable: installed, Rollback: true, RollbackTimeout: timeout})
		if err == nil || !strings.Contains(err.Error(), "RollbackTimeout") {
			t.Fatalf("RollbackTimeout %v: err = %v", timeout, err)
		}
	}
	if got, _ := os.ReadFile(installed); string(got[len(got)-3:]) != "old" {
		t.Fatal("the executable changed")
	}
	if entries, _ := os.ReadDir(dir); len(entries) != 2 {
		t.Fatalf("files left behind: %v", entries)
	}
}

func TestWhileAnUpdateIsOnTrialAnotherStartNeitherInstallsConfirmsNorCleansUpOverIt(t *testing.T) {
	dir := t.TempDir()
	installed, file := filepath.Join(dir, "OnTrial"), filepath.Join(dir, "another")
	files := updateFiles(installed)
	trialBuild, previous, another := append(nativeMagic(), "trial build"...), append(nativeMagic(), "previous build"...), append(nativeMagic(), "another build"...)
	os.WriteFile(installed, trialBuild, 0o755)
	os.WriteFile(files.old, previous, 0o755)
	os.WriteFile(files.trial, []byte(digest(trialBuild)+"\n"), 0o644)
	os.WriteFile(files.alive, nil, 0o644)
	os.WriteFile(file, another, 0o755)
	for _, options := range []InstallUpdateOptions{{Executable: installed, Rollback: true}, {Executable: installed, NoRestart: true}} {
		if err := InstallUpdate(file, options); err == nil || !strings.Contains(err.Error(), "on trial") {
			t.Fatalf("InstallUpdate(%+v) = %v", options, err)
		}
	}
	// This process was not started on trial.
	if ConfirmUpdate() {
		t.Fatal("a start not on trial confirmed it")
	}
	CleanupUpdate(installed)
	for path, want := range map[string][]byte{installed: trialBuild, files.old: previous, files.trial: []byte(digest(trialBuild) + "\n"), file: another} {
		if got, _ := os.ReadFile(path); !bytes.Equal(got, want) {
			t.Fatalf("%s changed", filepath.Base(path))
		}
	}
	// Once the trial is decided, the previous build goes with the next cleanup.
	os.Remove(files.trial)
	CleanupUpdate(installed)
	if _, err := os.Stat(files.old); !os.IsNotExist(err) {
		t.Fatal("the previous build was kept after the trial")
	}
}

func TestOnlyTheProcessOnTrialConfirmsIt(t *testing.T) {
	marker := filepath.Join(t.TempDir(), "child.update-healthy")
	self, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	command := exec.Command(self)
	command.Env = append(os.Environ(), "TARVE_GO_UPDATE_APP=confirm", updateTrialEnv+"="+marker)
	out, err := command.Output()
	if err != nil {
		t.Fatal(err)
	}
	// Its child neither inherits the marker nor confirms; it confirms once, its environment without the marker.
	if got := strings.TrimSpace(string(out)); got != "false false true false" {
		t.Fatalf("got %q", got)
	}
	if got, _ := os.ReadFile(marker); string(got) != strconv.Itoa(command.Process.Pid) {
		t.Fatalf("marker holds %q, want the pid %d", got, command.Process.Pid)
	}
}

// leb is unsigned LEB128, as deltas write numbers.
func leb(value uint64) []byte {
	var out []byte
	for {
		b := byte(value & 0x7f)
		if value >>= 7; value == 0 {
			return append(out, b)
		}
		out = append(out, b|0x80)
	}
}

func TestMalformedDeltasAreRefusedAndNoneWritesMoreThanTheReleasesSize(t *testing.T) {
	dir := t.TempDir()
	base, delta, output := filepath.Join(dir, "base"), filepath.Join(dir, "delta"), filepath.Join(dir, "out")
	os.WriteFile(base, bytes.Repeat([]byte{7}, 100), 0o644)
	gz := func(data []byte) []byte {
		var out bytes.Buffer
		writer := gzip.NewWriter(&out)
		writer.Write(data)
		writer.Close()
		return out.Bytes()
	}
	craft := func(target uint64, magic string, tail []byte, ops ...[]byte) []byte {
		data := append(append([]byte(magic), 1), leb(target)...)
		for _, op := range ops {
			data = append(data, op...)
		}
		return gz(append(data, tail...))
	}
	copyOp := func(offset, length uint64) []byte { return append(append([]byte{1}, leb(offset)...), leb(length)...) }
	add := func(data ...byte) []byte { return append(append([]byte{2}, leb(uint64(len(data)))...), data...) }
	end := []byte{0}
	apply := func(data []byte, size int64) (string, error) {
		os.Remove(output)
		os.WriteFile(delta, data, 0o644)
		return applyUpdateDelta(base, delta, output, size)
	}
	if got, err := apply(craft(10, deltaMagic, nil, copyOp(0, 6), add(1, 2, 3, 4), end), 10); err != nil || got != digest([]byte{7, 7, 7, 7, 7, 7, 1, 2, 3, 4}) {
		t.Fatalf("a good delta: %s, %v", got, err)
	}
	// 1-byte copies, each number padded to 8 bytes: 17 bytes unpacked per byte written.
	padded := append([]byte{1}, append(bytes.Repeat([]byte{0x80}, 7), 0)...)
	padded = append(padded, append(append([]byte{0x81}, bytes.Repeat([]byte{0x80}, 6)...), 0)...)
	for _, c := range []struct {
		name string
		data []byte
		size int64
		want string
	}{
		{"the size comes from the signed manifest", craft(10, deltaMagic, nil, copyOp(0, 10), end), 9, "builds 10 bytes, the release's executable has 9"},
		{"another format", craft(10, "TARVEDLX", nil, copyOp(0, 10), end), 10, "not a Tarve update delta"},
		{"an operation of no length", craft(10, deltaMagic, nil, copyOp(0, 0), copyOp(0, 10), end), 10, "no length"},
		{"literal bytes past the size", craft(10, deltaMagic, nil, add(bytes.Repeat([]byte{1}, 11)...), end), 10, "writes past"},
		{"copies past the size", craft(10, deltaMagic, nil, copyOp(0, 6), copyOp(0, 6), end), 10, "writes past"},
		{"a copy past the installed file", craft(10, deltaMagic, nil, copyOp(95, 10), end), 10, "reads past"},
		{"a copy from far past it", craft(10, deltaMagic, nil, copyOp(1<<52, 10), end), 10, "reads past"},
		{"a number too large", craft(10, deltaMagic, nil, []byte{1, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x7f}, end), 10, "invalid number"},
		{"an unknown operation", craft(10, deltaMagic, nil, []byte{9}, end), 10, "unknown operation 9"},
		{"no end", craft(10, deltaMagic, nil, copyOp(0, 10)), 10, "truncated"},
		{"too little", craft(10, deltaMagic, nil, copyOp(0, 5), end), 10, "incomplete"},
		{"data after the end", craft(10, deltaMagic, []byte{5}, copyOp(0, 10), end), 10, "after its end"},
		{"not gzip", []byte("not gzip at all"), 10, "not valid gzip"},
		{"cut-off gzip", craft(10, deltaMagic, nil, copyOp(0, 10), end)[:20], 10, "not valid gzip"},
		{"unpacking to far more than the size", gz(append(append([]byte(deltaMagic+"\x01"), leb(1<<20)...), bytes.Repeat(padded, 1<<20)...)), 1 << 20, "more than its target size allows"},
	} {
		if _, err := apply(c.data, c.size); err == nil || !strings.Contains(err.Error(), c.want) {
			t.Errorf("%s: err = %v, want %q", c.name, err, c.want)
		}
		if info, err := os.Stat(output); err == nil && info.Size() > c.size {
			t.Errorf("%s: wrote %d bytes", c.name, info.Size())
		}
	}
}

func TestWatchdogScriptAndArgumentsAreTheOnesUpdatesTsWrites(t *testing.T) {
	bun, err := exec.LookPath("bun")
	if err != nil {
		t.Skipf("bun unavailable: %v", err)
	}
	dir := t.TempDir()
	input := struct {
		Executable string
		Sha256     string
		TimeoutMs  int64
		Args       []string
	}{
		filepath.Join(dir, "it's ‘ünï’ $HOME", "App"),
		digest([]byte("build")),
		1234,
		[]string{"plain", "", "two words", `quote"inside`, `trailing\`, `back\\"slash`, "tab\there", "nbsp\u00a0x", "line\u2028x", "ü'’$HOME `x`"},
	}
	data, _ := json.Marshal(input)
	inputFile, script := filepath.Join(dir, "input.json"), filepath.Join(dir, "watchdog.ts")
	os.WriteFile(inputFile, data, 0o644)
	root, _ := filepath.Abs("../../..")
	source := func(name string) string {
		return filepath.ToSlash(filepath.Join(root, "packages", "core", "src", name))
	}
	os.WriteFile(script, []byte(fmt.Sprintf(`import { readFileSync } from "node:fs";
import { watchdogScript } from %q;
import { windowsCommandLine } from %q;
const input = JSON.parse(readFileSync(process.argv[2], "utf8"));
process.stdout.write(JSON.stringify({ script: watchdogScript(input.Executable, input.Sha256, input.TimeoutMs), commandLine: windowsCommandLine(input.Args) }));
`, source("updates.ts"), source("update-trial.ts"))), 0o644)
	command := exec.Command(bun, script, inputFile)
	command.Stderr = os.Stderr
	out, err := command.Output()
	if err != nil {
		t.Fatal(err)
	}
	var ts struct{ Script, CommandLine string }
	if err := json.Unmarshal(out, &ts); err != nil {
		t.Fatal(err)
	}
	want, got := strings.Split(ts.Script, "\n"), strings.Split(watchdogScript(input.Executable, input.Sha256, input.TimeoutMs), "\n")
	for i := 0; i < max(len(want), len(got)); i++ {
		if i >= len(want) || i >= len(got) || want[i] != got[i] {
			t.Fatalf("line %d differs from updates.ts:\nts: %q\ngo: %q", i+1, strings.Join(want[i:min(i+1, len(want))], ""), strings.Join(got[i:min(i+1, len(got))], ""))
		}
	}
	// The arguments a Windows watchdog starts the app with.
	if got := windowsCommandLine(input.Args); got != ts.CommandLine {
		t.Fatalf("the command line differs from update-trial.ts:\nts: %q\ngo: %q", ts.CommandLine, got)
	}
}

func TestAPlainInstallHoldsTheUpdateFilesWhileItSwapsAndLetsGoAfter(t *testing.T) {
	if runtime.GOOS != "windows" && runtime.GOOS != "linux" {
		t.Skipf("update files are held on Windows and Linux only, not on %s", runtime.GOOS)
	}
	dir := t.TempDir()
	installed, file := filepath.Join(dir, "Held"), filepath.Join(dir, "next.bin")
	files := updateFiles(installed)
	os.WriteFile(installed, append(nativeMagic(), "running build"...), 0o755)
	os.WriteFile(file, append(nativeMagic(), "next build"...), 0o755)
	// Another instance in the middle of a plain install: a rollback install, a plain one and a cleanup keep off.
	kept := append(nativeMagic(), "what that install keeps"...)
	os.WriteFile(files.old, kept, 0o755)
	if err := holdUpdateFiles(installed, "install\n"); err != nil {
		t.Fatal(err)
	}
	for _, options := range []InstallUpdateOptions{{Executable: installed, Rollback: true}, {Executable: installed, NoRestart: true}} {
		if err := InstallUpdate(file, options); err == nil || !strings.Contains(err.Error(), "being installed") {
			t.Fatalf("InstallUpdate(%+v) = %v", options, err)
		}
	}
	CleanupUpdate(installed)
	if got, _ := os.ReadFile(files.old); !bytes.Equal(got, kept) {
		t.Fatal("the cleanup removed what the install keeps")
	}
	releaseUpdateFiles(installed)
	if err := InstallUpdate(file, InstallUpdateOptions{Executable: installed, NoRestart: true}); err != nil {
		t.Fatal(err)
	}
	if got, _ := os.ReadFile(installed); !bytes.Equal(got, append(nativeMagic(), "next build"...)) {
		t.Fatal("the update was not installed")
	}
	for _, path := range []string{files.trial, files.alive} {
		if _, err := os.Stat(path); !os.IsNotExist(err) {
			t.Fatalf("%s was left behind", filepath.Base(path))
		}
	}
}

func TestUpdateRollbackEndToEnd(t *testing.T) {
	if runtime.GOOS != "windows" && runtime.GOOS != "linux" {
		t.Skipf("update rollback is not supported on %s", runtime.GOOS)
	}
	self, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	dir := t.TempDir()
	suffix := ""
	if runtime.GOOS == "windows" {
		suffix = ".exe"
	}
	build := func(version string) string {
		path := filepath.Join(dir, "builds", version, "App"+suffix)
		os.MkdirAll(filepath.Dir(path), 0o755)
		data, _ := os.ReadFile(self)
		os.WriteFile(path, append(data, fmt.Sprintf("%-16s", version)...), 0o755)
		return path
	}
	private, public := updateKeys(t)
	out := filepath.Join(dir, "out")
	server, asked := recordingServer(t, out)
	publish := func(version, from string) {
		tarveRelease(t, private, out, "Rollback", version, build(version), build(from))
	}
	finished := regexp.MustCompile(`current|error`)
	run := func(folder, version, timeout string) (string, string) {
		exe := filepath.Join(dir, folder, "App"+suffix)
		if version != "" {
			os.MkdirAll(filepath.Dir(exe), 0o755)
			data, _ := os.ReadFile(filepath.Join(dir, "builds", version, "App"+suffix))
			os.WriteFile(exe, data, 0o755)
		}
		log := filepath.Join(dir, folder, "log.txt")
		os.WriteFile(log, nil, 0o644)
		asked()
		command := exec.Command(exe, log, server.URL+"/latest.json", public, timeout)
		command.Env = append(os.Environ(), "TARVE_GO_UPDATE_APP=1")
		command.Dir = filepath.Dir(exe)
		if err := command.Start(); err != nil {
			t.Fatal(err)
		}
		command.Process.Release()
		deadline := time.Now().Add(60 * time.Second)
		for time.Now().Before(deadline) {
			if text, _ := os.ReadFile(log); finished.Match(text) {
				break
			}
			time.Sleep(100 * time.Millisecond)
		}
		text, _ := os.ReadFile(log)
		return string(text), exe
	}
	same := func(path, version string) bool {
		a, _ := os.ReadFile(path)
		b, _ := os.ReadFile(filepath.Join(dir, "builds", version, "App"+suffix))
		return bytes.Equal(a, b)
	}

	publish("1.0.1", "1.0.0")
	log, exe := run("app", "1.0.0", "4000")
	if log != "1.0.0\n1.0.1\ncurrent\n" || !same(exe, "1.0.1") {
		t.Fatalf("update to 1.0.1: log %q", log)
	}
	for _, name := range asked() {
		if name != "latest.json" && !strings.Contains(name, "-from-") {
			t.Fatalf("downloaded %s instead of the delta", name)
		}
	}
	deadline := time.Now().Add(10 * time.Second)
	for time.Now().Before(deadline) {
		if _, err := os.Stat(exe + ".update-trial"); os.IsNotExist(err) {
			break
		}
		time.Sleep(100 * time.Millisecond)
	}
	if _, err := os.Stat(exe + ".update-trial"); !os.IsNotExist(err) {
		t.Fatal("the confirmed trial was not closed")
	}

	publish("1.0.2", "1.0.1")
	if log, exe := run("app", "", "4000"); log != "1.0.1\n1.0.2\n1.0.1\ncurrent\n" || !same(exe, "1.0.1") {
		t.Fatalf("crashing 1.0.2: log %q", log)
	}
	if _, err := os.Stat(exe + ".update-bad"); err != nil {
		t.Fatal("the failed build was not recorded")
	}

	// A release that does not confirm in time is stopped with what it started and rolled back.
	// Quotes, typographic quotes, a $ and non-ASCII letters in the path reach the watchdog intact.
	publish("1.0.3", "1.0.1")
	hang := "hang it's ‘ünï’ $HOME"
	log, exe = run(hang, "1.0.1", "3000")
	if log != "1.0.1\n1.0.3\n1.0.1\ncurrent\n" || !same(exe, "1.0.1") {
		t.Fatalf("hanging 1.0.3: log %q", log)
	}
	pidsOf := func(folder string) []int {
		var pids []int
		if data, err := os.ReadFile(filepath.Join(dir, folder, "log.txt.pids")); err != nil || json.Unmarshal(data, &pids) != nil || len(pids) != 2 {
			t.Fatalf("pids of the hung release: %v", err)
		}
		return pids
	}
	// stopHelper stops the helper the hung release started in folder, should it outlive the rollback.
	stopHelper := func(folder string) {
		if helper, err := os.FindProcess(pidsOf(folder)[1]); err == nil {
			helper.Kill()
		}
	}
	pids := pidsOf(hang)
	if processRunning(pids[0]) {
		t.Fatalf("the hung release (process %d) still runs", pids[0])
	}
	// The helper left the app's session and process group, but runs the failed build: the restore ends it, user scope or not.
	if processRunning(pids[1]) {
		t.Fatalf("the helper of the hung release (process %d) still runs", pids[1])
	}
	builtAs := func(version string) string { return filepath.Join(dir, "builds", version, "App"+suffix) }
	sha := func(path string) string {
		data, _ := os.ReadFile(path)
		return digest(data)
	}
	if got, _ := os.ReadFile(exe + ".update-bad"); string(got) != sha(builtAs("1.0.3"))+"\n" {
		t.Fatalf(".update-bad holds %q", got)
	}
	gone := func(exe string, which ...string) {
		t.Helper()
		files := updateFiles(exe)
		paths := map[string]string{"old": files.old, "fresh": files.fresh, "trial": files.trial, "alive": files.alive, "watchdog": files.watchdog, "healthy": files.healthy}
		for _, name := range which {
			if _, err := os.Stat(paths[name]); !os.IsNotExist(err) {
				t.Fatalf("%s was left behind", filepath.Base(paths[name]))
			}
		}
	}
	waitFor := func(what string, ready func() bool, limit time.Duration) {
		t.Helper()
		deadline := time.Now().Add(limit)
		for !ready() {
			if time.Now().After(deadline) {
				t.Fatalf("still waiting for %s after %v", what, limit)
			}
			time.Sleep(100 * time.Millisecond)
		}
	}
	// The watchdog starts the previous version before the trial's files go, the record last.
	waitFor("the record to go", func() bool { _, err := os.Stat(updateFiles(exe).trial); return os.IsNotExist(err) }, 10*time.Second)
	gone(exe, "old", "fresh", "alive", "watchdog", "healthy")

	// What a restart (or a killed watchdog) leaves mid-update in folder: the trial record, the
	// watchdog script (unless noScript), a heartbeat gone stale, and the builds as the step it
	// stopped at left them. The start that picks it up passes its own arguments on.
	type state struct {
		exe, old, fresh, trial string
		bad                    []string
		noScript               bool
	}
	interrupted := func(folder string, s state) string {
		exe := filepath.Join(dir, folder, "App"+suffix)
		os.MkdirAll(filepath.Dir(exe), 0o755)
		files := updateFiles(exe)
		put := func(path, version string) {
			if version != "" {
				data, _ := os.ReadFile(builtAs(version))
				os.WriteFile(path, data, 0o755)
			}
		}
		put(exe, s.exe)
		put(files.old, s.old)
		put(files.fresh, s.fresh)
		if s.trial == "" {
			s.trial = "1.0.3"
		}
		os.WriteFile(files.trial, []byte(sha(builtAs(s.trial))+"\n"), 0o644)
		var bad string
		for _, version := range s.bad {
			bad += sha(builtAs(version)) + "\n"
		}
		if bad != "" {
			os.WriteFile(files.bad, []byte(bad), 0o644)
		}
		if !s.noScript {
			os.WriteFile(files.watchdog, []byte(watchdogScript(exe, sha(builtAs(s.trial)), 3000)), 0o644)
		}
		os.WriteFile(files.alive, nil, 0o644)
		stale := time.Now().Add(-time.Minute)
		os.Chtimes(files.alive, stale, stale)
		return exe
	}
	// The app's arguments in folder (its log, update URL, key and trial time).
	appArgs := func(folder string) []string {
		return []string{filepath.Join(dir, folder, "log.txt"), server.URL + "/latest.json", public, "3000"}
	}
	logOf := func(folder string) string {
		text, _ := os.ReadFile(filepath.Join(dir, folder, "log.txt"))
		return string(text)
	}

	// finishedStarts reports, once folder's log shows that many starts of the app finished, whether
	// the release ran once and then the previous version for each launch.
	finishedStarts := func(folder string, starts int) bool {
		deadline := time.Now().Add(60 * time.Second)
		for time.Now().Before(deadline) && strings.Count(logOf(folder), "current\n") < starts {
			time.Sleep(100 * time.Millisecond)
		}
		lines := strings.Fields(logOf(folder))
		want := []string{"1.0.3"}
		for range starts {
			want = append(want, "1.0.1", "current")
		}
		if len(lines) == 0 || lines[0] != "1.0.3" {
			return false
		}
		sort.Strings(lines)
		sort.Strings(want)
		return slices.Equal(lines, want)
	}

	// Two watchdogs of one trial: the second hands its launch to the first, which tries the release
	// once and then starts both. Each from a start that exits at once, as a start that finds the
	// watchdog gone does.
	exe = interrupted("two watchdogs", state{exe: "1.0.1", old: "1.0.1", fresh: "1.0.3"})
	os.WriteFile(filepath.Join(dir, "two watchdogs", "log.txt"), nil, 0o644)
	var launches sync.WaitGroup
	for range 2 {
		launches.Add(1)
		go func() {
			defer launches.Done()
			command := exec.Command(self, append([]string{exe, filepath.Dir(exe)}, appArgs("two watchdogs")...)...)
			command.Env = append(os.Environ(), "TARVE_GO_UPDATE_APP=launch")
			if out, err := command.CombinedOutput(); err != nil {
				t.Errorf("launching a watchdog: %v %s", err, out)
			}
		}()
	}
	launches.Wait()
	ok := finishedStarts("two watchdogs", 2)
	stopHelper("two watchdogs")
	if log := logOf("two watchdogs"); !ok || !same(exe, "1.0.1") {
		t.Fatalf("two watchdogs: log %q", log)
	}
	if got, _ := os.ReadFile(exe + ".update-bad"); string(got) != sha(builtAs("1.0.3"))+"\n" {
		t.Fatalf("two watchdogs: .update-bad holds %q", got)
	}
	waitFor("the record to go", func() bool { _, err := os.Stat(updateFiles(exe).trial); return os.IsNotExist(err) }, 10*time.Second)
	gone(exe, "fresh", "watchdog", "healthy")

	// A launch during a trial is handed to the watchdog and starts once the trial is decided; the
	// restore ends the failed build wherever it runs.
	exe = interrupted("second launch", state{exe: "1.0.1", old: "1.0.1", fresh: "1.0.3"})
	os.WriteFile(filepath.Join(dir, "second launch", "log.txt"), nil, 0o644)
	start := func(args []string, env ...string) <-chan int {
		command := exec.Command(exe, args...)
		command.Env = append(os.Environ(), env...)
		command.Dir = filepath.Dir(exe)
		if err := command.Start(); err != nil {
			t.Fatal(err)
		}
		exited := make(chan int, 1)
		go func() {
			command.Wait()
			exited <- command.ProcessState.ExitCode()
		}()
		return exited
	}
	start(appArgs("second launch"), "TARVE_GO_UPDATE_APP=1")
	deadline = time.Now().Add(60 * time.Second)
	for time.Now().Before(deadline) && !strings.Contains(logOf("second launch"), "1.0.3") {
		time.Sleep(100 * time.Millisecond)
	}
	// A second launch, as from a second click: it leaves at once, before the verdict, without running the release.
	select {
	case code := <-start(appArgs("second launch"), "TARVE_GO_UPDATE_APP=1"):
		if code != 0 {
			t.Fatalf("second launch: exit code %d", code)
		}
	case <-time.After(15 * time.Second):
		t.Fatal("second launch: still running")
	}
	if _, err := os.Stat(exe + ".update-trial"); err != nil {
		t.Fatal("second launch: it left after the verdict")
	}
	// Two more from one process id, as Windows hands a later start the id of one gone: neither replaces the other.
	for range 2 {
		if handed, err := handOver(exe, appArgs("second launch"), filepath.Dir(exe)); !handed || err != nil {
			t.Fatalf("a launch from this process: handed %v, %v", handed, err)
		}
	}
	// The release running outside the watchdog's job or scope, let through by the startup check (as a process the app started that left the job).
	stray := start(nil, "TARVE_GO_UPDATE_APP=sleep", updateWatchedEnv+"="+sha(builtAs("1.0.3")))
	ok = finishedStarts("second launch", 4)
	stopHelper("second launch")
	if log := logOf("second launch"); !ok || !same(exe, "1.0.1") {
		t.Fatalf("second launch: log %q", log)
	}
	select {
	case <-stray:
	case <-time.After(5 * time.Second):
		t.Fatal("the release running outside the watchdog's job still runs")
	}
	waitFor("the record to go", func() bool { _, err := os.Stat(updateFiles(exe).trial); return os.IsNotExist(err) }, 10*time.Second)
	gone(exe, "fresh", "watchdog", "healthy")
	launchesIn := func(exe string) []string {
		var names []string
		entries, _ := os.ReadDir(filepath.Dir(exe))
		for _, entry := range entries {
			if strings.HasPrefix(entry.Name(), filepath.Base(updateFiles(exe).launch)) {
				names = append(names, entry.Name())
			}
		}
		return names
	}
	if left := launchesIn(exe); len(left) != 0 {
		t.Fatalf("second launch: launches left %v", left)
	}
	// A restore that keeps failing keeps the lock and its heartbeat, takes launches meanwhile, and
	// starts them with its own once the previous build is back. Nothing a watchdog could see or end
	// keeps the previous build out: on Windows a handle that does not share deleting (a scanner's),
	// on Linux, where only a failing rename can, a folder standing where it was.
	exe = interrupted("stuck restore", state{exe: "1.0.1", old: "1.0.1", fresh: "1.0.3"})
	files := updateFiles(exe)
	os.WriteFile(filepath.Join(dir, "stuck restore", "log.txt"), nil, 0o644)
	start(appArgs("stuck restore"), "TARVE_GO_UPDATE_APP=1")
	waitFor("the release", func() bool { _, err := os.Stat(filepath.Join(dir, "stuck restore", "log.txt.pids")); return err == nil }, 60*time.Second)
	var release func()
	if runtime.GOOS == "windows" {
		release = windowsHolding(t, files.old, "Read")
	} else {
		parked := filepath.Join(dir, "stuck restore", "parked")
		os.Rename(files.old, parked)
		os.Mkdir(files.old, 0o755)
		release = func() {
			os.Remove(files.old)
			os.Rename(parked, files.old)
		}
	}
	failed := sha(builtAs("1.0.3"))
	waitFor("the failed build's record", func() bool { got, _ := os.ReadFile(files.bad); return strings.Contains(string(got), failed) }, 60*time.Second)
	recorded, _ := os.Stat(files.bad)
	// Past twice the 10 s a Windows restore tries for in one go: still holding the lock and beating.
	waitFor("the heartbeat", func() bool {
		info, err := os.Stat(files.alive)
		return err == nil && info.ModTime().After(recorded.ModTime().Add(25*time.Second))
	}, 45*time.Second)
	if _, err := os.Stat(files.trial); err != nil || !watchdogRuns(exe) || logOf("stuck restore") != "1.0.3\n" {
		release()
		t.Fatalf("stuck restore: the watchdog let go (log %q)", logOf("stuck restore"))
	}
	// A launch meanwhile hands itself over and leaves at once.
	select {
	case code := <-start(appArgs("stuck restore"), "TARVE_GO_UPDATE_APP=1"):
		if code != 0 {
			release()
			t.Fatalf("a launch during the restore: exit code %d", code)
		}
	case <-time.After(15 * time.Second):
		release()
		t.Fatal("a launch during the restore: still running")
	}
	release()
	ok = finishedStarts("stuck restore", 2)
	stopHelper("stuck restore")
	if log := logOf("stuck restore"); !ok || !same(exe, "1.0.1") {
		t.Fatalf("stuck restore: log %q", log)
	}
	waitFor("the record to go", func() bool { _, err := os.Stat(files.trial); return os.IsNotExist(err) }, 10*time.Second)
	gone(exe, "old", "fresh", "alive", "watchdog", "healthy")

	// Launches a stopped watchdog was handed, one it had already taken too, start with the watchdog
	// the next start launches: restored but not yet closed, with two launches waiting.
	exe = interrupted("orphans", state{exe: "1.0.1", bad: []string{"1.0.3"}})
	request := launchText(appArgs("orphans"), filepath.Join(dir, "orphans"))
	os.WriteFile(updateFiles(exe).launch+"1234-waiting", []byte(request), 0o644)
	os.WriteFile(updateFiles(exe).launch+"1234-taken.taken", []byte(request), 0o644)
	run("orphans", "", "3000")
	waitFor("three starts", func() bool { return strings.Count(logOf("orphans"), "current\n") == 3 }, 30*time.Second)
	if lines := strings.Fields(logOf("orphans")); !slices.Equal(slices.Sorted(slices.Values(lines)), []string{"1.0.1", "1.0.1", "1.0.1", "current", "current", "current"}) {
		t.Fatalf("orphans: log %q", logOf("orphans"))
	}
	waitFor("the record to go", func() bool { _, err := os.Stat(updateFiles(exe).trial); return os.IsNotExist(err) }, 10*time.Second)
	if left := launchesIn(exe); len(left) != 0 {
		t.Fatalf("orphans: launches left %v", left)
	}

	// lockedApp puts the app at 1.0.1 in folder, its update lock held from another process as a
	// watchdog holds it until the result is called.
	lockedApp := func(folder string) (string, func()) {
		exe := filepath.Join(dir, folder, "App"+suffix)
		os.MkdirAll(filepath.Dir(exe), 0o755)
		previous, _ := os.ReadFile(builtAs("1.0.1"))
		os.WriteFile(exe, previous, 0o755)
		os.WriteFile(filepath.Join(dir, folder, "log.txt"), nil, 0o644)
		if runtime.GOOS == "windows" {
			return exe, windowsHolding(t, updateFiles(exe).lock, "None")
		}
		return exe, holding(t, "flock", "-x", updateFiles(exe).lock, "sh", "-c", "echo held; cat >/dev/null")
	}

	// An update installed while the previous trial's watchdog closes waits for it to let go of the
	// lock, then is tried under a watchdog of its own. That watchdog, its record and heartbeat gone,
	// still holds the lock through its last flush.
	exe, release = lockedApp("closing watchdog")
	files = updateFiles(exe)
	start(appArgs("closing watchdog"), "TARVE_GO_UPDATE_APP=1")
	waitFor("the update staged", func() bool { _, err := os.Stat(files.fresh); return err == nil }, 60*time.Second)
	staged, err := os.Stat(files.alive)
	if err != nil {
		t.Fatal(err)
	}
	// Waiting, the install keeps its heartbeat; a watchdog started at once hands its launch to the closing one.
	waitFor("the install's heartbeat or a launch handed over", func() bool {
		info, err := os.Stat(files.alive)
		return len(launchesIn(exe)) > 0 || err == nil && info.ModTime().After(staged.ModTime())
	}, 60*time.Second)
	handed := launchesIn(exe)
	release()
	if len(handed) != 0 {
		t.Fatalf("closing watchdog: a launch was handed to it: %v", handed)
	}
	waitFor("the update's verdict", func() bool { return strings.Contains(logOf("closing watchdog"), "current") }, 60*time.Second)
	stopHelper("closing watchdog")
	if log := logOf("closing watchdog"); log != "1.0.1\n1.0.3\n1.0.1\ncurrent\n" || !same(exe, "1.0.1") {
		t.Fatalf("closing watchdog: log %q", log)
	}
	if got, _ := os.ReadFile(files.bad); string(got) != sha(builtAs("1.0.3"))+"\n" {
		t.Fatalf("closing watchdog: .update-bad holds %q", got)
	}

	// An update installed while the lock stays held longer than a watchdog closes in (one frozen
	// while it closes, or another process holding it) is undone, and the install fails without
	// launching a watchdog.
	exe, release = lockedApp("lock kept")
	start(appArgs("lock kept"), "TARVE_GO_UPDATE_APP=1")
	waitFor("the install's error", func() bool { return strings.Contains(logOf("lock kept"), "error") }, 150*time.Second)
	release()
	if log := logOf("lock kept"); !strings.HasPrefix(log, "1.0.1\nerror "+filepath.Base(updateFiles(exe).lock)+" is still held after") || !same(exe, "1.0.1") {
		t.Fatalf("lock kept: log %q", log)
	}
	gone(exe, "trial", "fresh", "alive", "watchdog", "old")

	// An update whose trial a watchdog of the trial before ends while the install waits for the lock
	// fails without launching its watchdog.
	exe, release = lockedApp("ended while waiting")
	files = updateFiles(exe)
	exited := start(appArgs("ended while waiting"), "TARVE_GO_UPDATE_APP=1")
	waitFor("the update staged", func() bool { _, err := os.Stat(files.fresh); return err == nil }, 60*time.Second)
	if staged, err = os.Stat(files.alive); err != nil {
		t.Fatal(err)
	}
	waitFor("the install's heartbeat", func() bool {
		info, err := os.Stat(files.alive)
		return err == nil && info.ModTime().After(staged.ModTime())
	}, 60*time.Second)
	// Waiting: as a second watchdog of the trial before does once it holds the lock and finds a record not its own.
	for _, path := range []string{files.fresh, files.watchdog, files.trial} {
		if err := os.Remove(path); err != nil {
			t.Fatal(err)
		}
	}
	release()
	select {
	case code := <-exited:
		if log := logOf("ended while waiting"); code == 0 || !strings.Contains(log, "ended this update's trial while the install waited for it to close") || !same(exe, "1.0.1") {
			t.Fatalf("ended while waiting: exit code %d, log %q", code, log)
		}
	case <-time.After(60 * time.Second):
		t.Fatal("ended while waiting: the install still runs")
	}

	// A trial nothing can finish ends at the next start, which says why and keeps the build in place.
	stderrOf := func(folder string, env ...string) string {
		os.WriteFile(filepath.Join(dir, folder, "log.txt"), nil, 0o644)
		command := exec.Command(filepath.Join(dir, folder, "App"+suffix), appArgs(folder)...)
		command.Env = append(append(os.Environ(), "TARVE_GO_UPDATE_APP=1"), env...)
		command.Dir = filepath.Join(dir, folder)
		var stderr bytes.Buffer
		command.Stderr = &stderr
		command.Run()
		return stderr.String()
	}
	// Cut short before its watchdog script: the release staged, the record without a script.
	exe = interrupted("unscripted", state{exe: "1.0.1", old: "1.0.1", fresh: "1.0.3", bad: []string{"1.0.3"}, noScript: true})
	// A launch some watchdog was handed: it goes with the trial, without starting.
	os.WriteFile(updateFiles(exe).launch+"1234-waiting", []byte(launchText(appArgs("unscripted"), filepath.Join(dir, "unscripted"))), 0o644)
	if stderr := stderrOf("unscripted"); !strings.Contains(stderr, "ended without its watchdog, keeping the build in place: the install or cleanup that held it was cut short") {
		t.Fatalf("unscripted: stderr %q", stderr)
	}
	if log := logOf("unscripted"); log != "1.0.1\ncurrent\n" || !same(exe, "1.0.1") {
		t.Fatalf("unscripted: log %q", log)
	}
	gone(exe, "fresh", "trial", "watchdog", "alive")
	if left := launchesIn(exe); len(left) != 0 {
		t.Fatalf("unscripted: launches left %v", left)
	}
	// A watchdog that cannot start: the error reaches stderr, the trial ends, nothing blocks the next install.
	exe = interrupted("stranded", state{exe: "1.0.1", old: "1.0.0", trial: "1.0.1", bad: []string{"1.0.3"}})
	missing, reason := "PATH="+filepath.Join(dir, "no tools"), "the update watchdog needs flock and setsid"
	if runtime.GOOS == "windows" {
		missing, reason = "SystemRoot="+filepath.Join(dir, "no windows"), "could not start the update watchdog (PowerShell)"
	}
	if stderr := stderrOf("stranded", missing); !strings.Contains(stderr, "the update trial of App"+suffix+" ended without its watchdog, keeping the build in place: "+reason) {
		t.Fatalf("stranded: stderr %q", stderr)
	}
	if !same(exe, "1.0.1") {
		t.Fatal("stranded: the build in place changed")
	}
	gone(exe, "fresh", "trial", "watchdog", "alive")

	// Before the swap: the next start (the previous version) has the watchdog swap, try and roll back the release.
	exe = interrupted("before swap", state{exe: "1.0.1", old: "1.0.1", fresh: "1.0.3"})
	log, _ = run("before swap", "", "3000")
	stopHelper("before swap")
	if log != "1.0.3\n1.0.1\ncurrent\n" || !same(exe, "1.0.1") {
		t.Fatalf("before the swap: log %q", log)
	}
	// During the trial: the release, started again, is supervised again and rolled back.
	exe = interrupted("during trial", state{exe: "1.0.3", old: "1.0.1"})
	log, _ = run("during trial", "", "3000")
	stopHelper("during trial")
	if log != "1.0.3\n1.0.1\ncurrent\n" || !same(exe, "1.0.1") {
		t.Fatalf("during the trial: log %q", log)
	}
	// Recorded as failed but not yet restored: rolled back at once, without running it again.
	exe = interrupted("recorded", state{exe: "1.0.3", old: "1.0.1", bad: []string{"1.0.3"}})
	if log, _ := run("recorded", "", "3000"); log != "1.0.1\ncurrent\n" || !same(exe, "1.0.1") {
		t.Fatalf("recorded as failed: log %q", log)
	}
	// Restored but not yet closed: the previous version carries on.
	exe = interrupted("restored", state{exe: "1.0.1", bad: []string{"1.0.3"}})
	if log, _ := run("restored", "", "3000"); log != "1.0.1\ncurrent\n" {
		t.Fatalf("restored: log %q", log)
	}
	waitFor("the record to go", func() bool { _, err := os.Stat(updateFiles(exe).trial); return os.IsNotExist(err) }, 10*time.Second)
	// A release that cannot start at all is rolled back like one that crashes.
	broken := builtAs("broken")
	os.MkdirAll(filepath.Dir(broken), 0o755)
	os.WriteFile(broken, append(nativeMagic(), bytes.Repeat([]byte("Z"), 4096)...), 0o755)
	exe = interrupted("unstartable", state{exe: "1.0.1", old: "1.0.1", fresh: "broken", trial: "broken", bad: []string{"1.0.3"}})
	if log, _ := run("unstartable", "", "3000"); log != "1.0.1\ncurrent\n" || !same(exe, "1.0.1") {
		t.Fatalf("unstartable: log %q", log)
	}
	if got, _ := os.ReadFile(exe + ".update-bad"); string(got) != sha(builtAs("1.0.3"))+"\n"+sha(broken)+"\n" {
		t.Fatalf(".update-bad holds %q", got)
	}
}

// holding runs name with args, which writes a line once it holds what it holds, and returns what
// lets it go; the test lets it go at the latest when it ends, failed or not.
func holding(t *testing.T, name string, args ...string) func() {
	t.Helper()
	command := exec.Command(name, args...)
	stdin, _ := command.StdinPipe()
	stdout, _ := command.StdoutPipe()
	if err := command.Start(); err != nil {
		t.Fatal(err)
	}
	var once sync.Once
	release := func() {
		once.Do(func() {
			stdin.Close()
			command.Wait()
		})
	}
	t.Cleanup(release)
	if _, err := stdout.Read(make([]byte, 1)); err != nil {
		t.Fatalf("%s ended before it held anything: %v", name, err)
	}
	return release
}

// windowsHolding opens path from another process on Windows, sharing share (a FileShare name), and
// returns what lets it go.
func windowsHolding(t *testing.T, path, share string) func() {
	t.Helper()
	return holding(t, "powershell.exe", "-NoProfile", "-NonInteractive", "-Command",
		fmt.Sprintf("$h = [IO.File]::Open('%s', 'OpenOrCreate', 'Read', '%s'); [Console]::Out.WriteLine('held'); [void][Console]::In.ReadToEnd(); $h.Close()", path, share))
}

func TestAStartCheckingForTheWatchdogWhileAnotherChecksSeesNoneAndOneAWatchdogHolds(t *testing.T) {
	if runtime.GOOS != "windows" && runtime.GOOS != "linux" {
		t.Skipf("update rollback is not supported on %s", runtime.GOOS)
	}
	exe := filepath.Join(t.TempDir(), "App")
	lock := updateFiles(exe).lock
	os.WriteFile(lock, nil, 0o644)
	// The lock held from another process, shared as a start's check holds it or exclusively as a watchdog does.
	held := func(shared bool) func() {
		if runtime.GOOS == "windows" {
			share := "None"
			if shared {
				share = "ReadWrite"
			}
			return windowsHolding(t, lock, share)
		}
		mode := "-x"
		if shared {
			mode = "-s"
		}
		return holding(t, "flock", mode, lock, "sh", "-c", "echo held; cat >/dev/null")
	}
	release := held(true)
	runs := watchdogRuns(exe)
	release()
	if runs {
		t.Fatal("a start's check kept another start's check out")
	}
	release = held(false)
	defer release()
	if !watchdogRuns(exe) {
		t.Fatal("a watchdog's lock went unseen")
	}
}

// stderrOf runs run with os.Stderr going to a pipe and returns what it wrote there.
func stderrOf(t *testing.T, run func()) string {
	t.Helper()
	reader, writer, err := os.Pipe()
	if err != nil {
		t.Fatal(err)
	}
	saved := os.Stderr
	os.Stderr = writer
	run()
	os.Stderr = saved
	writer.Close()
	said, _ := io.ReadAll(reader)
	return string(said)
}

func TestAStartThatCannotCheckTheLockCarriesOnAsWhenNoWatchdogRuns(t *testing.T) {
	if runtime.GOOS != "windows" && runtime.GOOS != "linux" {
		t.Skipf("update rollback is not supported on %s", runtime.GOOS)
	}
	exe := filepath.Join(t.TempDir(), "App")
	files := updateFiles(exe)
	os.WriteFile(files.trial, []byte(strings.Repeat("0", 64)+"\n"), 0o644)
	os.WriteFile(files.alive, nil, 0o644)
	// A lock the check cannot open: a folder.
	os.Mkdir(files.lock, 0o755)
	// Its heartbeat fresh: an install or cleanup holds the record, and the start carries on.
	if said := stderrOf(t, func() { resumeUpdateTrial(exe, nil) }); said != "" {
		t.Fatalf("a start beside a fresh heartbeat said %q", said)
	}
	// Its heartbeat stale: the trial cannot end either, which the start says, and carries on.
	stale := time.Now().Add(-time.Minute)
	os.Chtimes(files.alive, stale, stale)
	if said := stderrOf(t, func() { resumeUpdateTrial(exe, nil) }); !strings.Contains(said, "the update trial of App could not end without its watchdog") {
		t.Fatalf("a start that could not end the trial said %q", said)
	}
	if _, err := os.Stat(files.trial); err != nil {
		t.Fatal("the trial record is gone")
	}
}

func TestAStartWhoseLockCheckFailsTakesItsRequestBack(t *testing.T) {
	folder := t.TempDir()
	exe := filepath.Join(folder, "App")
	files := updateFiles(exe)
	os.WriteFile(files.alive, nil, 0o644)
	// A lock the check cannot open: a folder.
	os.Mkdir(files.lock, 0o755)
	if handed, err := handOver(exe, []string{"--flag"}, folder); handed || err == nil {
		t.Fatalf("handOver = %v, %v; want the check's error", handed, err)
	}
	entries, _ := os.ReadDir(folder)
	for _, entry := range entries {
		if strings.HasPrefix(entry.Name(), filepath.Base(files.launch)) {
			t.Fatalf("%s is left for a watchdog to start", entry.Name())
		}
	}
}

func TestWithdrawTellsALaunchTakenFromOneItCannotTakeBack(t *testing.T) {
	request := filepath.Join(t.TempDir(), "App.update-launch-1-a")
	if withdrawn, err := withdraw(request); withdrawn || err != nil {
		t.Fatalf("a launch the watchdog took: withdraw = %v, %v; want false, nil", withdrawn, err)
	}
	// In place, but the rename fails (onto a folder that is not empty): not taken by the watchdog.
	os.WriteFile(request, nil, 0o644)
	os.MkdirAll(filepath.Join(request+".tmp", "held"), 0o755)
	if withdrawn, err := withdraw(request); withdrawn || err == nil {
		t.Fatalf("a launch that could not be renamed: withdraw = %v, %v; want the error", withdrawn, err)
	}
	os.RemoveAll(request + ".tmp")
	if withdrawn, err := withdraw(request); !withdrawn || err != nil {
		t.Fatalf("a launch in place: withdraw = %v, %v; want true, nil", withdrawn, err)
	}
	if _, err := os.Stat(request); !errors.Is(err, os.ErrNotExist) {
		t.Fatal("the launch taken back is still there")
	}
}

// slowedFile is a file on a disk that takes write for each write and sync for each flush; after
// each it notes how old the heartbeat alive has become.
type slowedFile struct {
	*os.File
	write, sync time.Duration
	alive       string
	oldest      time.Duration
}

func (f *slowedFile) note() {
	if info, err := os.Stat(f.alive); err == nil && time.Since(info.ModTime()) > f.oldest {
		f.oldest = time.Since(info.ModTime())
	}
}

func (f *slowedFile) Write(data []byte) (int, error) {
	time.Sleep(f.write)
	f.note()
	return f.File.Write(data)
}

func (f *slowedFile) Sync() error {
	time.Sleep(f.sync)
	f.note()
	return f.File.Sync()
}

func TestACopyBeatsAsItStartsAndAtLeastEvery2sPlusAWriteAndAFlush(t *testing.T) {
	folder := t.TempDir()
	from, to, alive := filepath.Join(folder, "from"), filepath.Join(folder, "to"), filepath.Join(folder, "alive")
	data := bytes.Repeat([]byte{7}, 4<<20)
	os.WriteFile(from, data, 0o644)
	// The heartbeat as old as it may be when an install starts copying.
	os.WriteFile(alive, nil, 0o644)
	stale := time.Now().Add(-time.Minute)
	os.Chtimes(alive, stale, stale)
	source, err := os.Open(from)
	if err != nil {
		t.Fatal(err)
	}
	defer source.Close()
	file, err := os.Create(to)
	if err != nil {
		t.Fatal(err)
	}
	// A disk that takes 1.1 s for each 1 MiB write and 0.1 s for each flush.
	target := &slowedFile{File: file, write: 1100 * time.Millisecond, sync: 100 * time.Millisecond, alive: alive}
	err = copyFlushed(target, source, alive)
	file.Close()
	target.note()
	if err != nil {
		t.Fatal(err)
	}
	if bound := 2*time.Second + target.write + target.sync + 500*time.Millisecond; target.oldest > bound {
		t.Fatalf("the heartbeat reached %v, over %v", target.oldest, bound)
	}
	if copied, _ := os.ReadFile(to); !bytes.Equal(copied, data) {
		t.Fatal("the copy differs from its source")
	}
}
