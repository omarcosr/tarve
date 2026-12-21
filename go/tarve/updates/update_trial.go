package updates

// The files of an update installed with Rollback and what a Go app that imports this package does
// about them when it starts, as @tarve/core's src/update-trial.ts: the same files, the same lock,
// the same watchdog. When the package loads, it takes TARVE_UPDATE_TRIAL out of the environment,
// so that only the process on trial (and not its children) can confirm the trial, it hands a
// launch made while the watchdog runs to the watchdog, and it picks up a trial whose watchdog is
// gone (the machine restarted, the watchdog was killed) by starting the watchdog again, or, when
// none can start, ends that trial and says why. Without a trial that
// costs one stat, on Windows and Linux only; an app that does not import the package pays nothing.

import (
	"crypto/rand"
	"encoding/hex"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strconv"
	"strings"
	"sync"
	"time"
)

const (
	updateTrialEnv = "TARVE_UPDATE_TRIAL"
	// The SHA-256 of the build on trial, in the environment of the app on trial and of what it starts
	// (inside the watchdog's job or scope).
	updateWatchedEnv = "TARVE_UPDATE_WATCHED"
	// The watchdog rewrites `alive` every second; older than this, it is gone.
	updateWatchdogStale = 10 * time.Second
	// Windows PowerShell started without a console exits at once: a hidden PowerShell checks that
	// it may run the watchdog (not in Constrained Language mode) and starts it in a hidden console
	// of its own, which outlives this process. The watchdog reads its script from the file the
	// variable names. The same launcher as update-trial.ts.
	updateWindowsLauncher = "if ($ExecutionContext.SessionState.LanguageMode -ne 'FullLanguage') { exit 3 }; " +
		"Start-Process -FilePath (Join-Path $PSHOME 'powershell.exe') -WindowStyle Hidden -ArgumentList '-NoProfile','-NonInteractive','-Command','Invoke-Expression ([IO.File]::ReadAllText($env:TARVE_UPDATE_SCRIPT, [Text.Encoding]::UTF8))'"
	// The watchdog takes its lock with flock and leaves this process's session with setsid (both
	// util-linux); "$@" is the script and the app's arguments. The same launcher as update-trial.ts.
	updateLinuxLauncher = `command -v flock >/dev/null 2>&1 && command -v setsid >/dev/null 2>&1 || exit 4; setsid /bin/sh "$@" </dev/null >/dev/null 2>&1 &`
)

// updatePaths are the files beside the executable while an update is installed: the previous
// build (old), the new one until the watchdog swaps it in (fresh), the record of the build on trial
// (trial: its SHA-256; an install or cleanup also holds it, exclusively created, while it changes
// these files, so while it exists nothing else touches them), the heartbeat of the watchdog or of
// that install (alive), the lock a watchdog holds for its whole life (lock: an exclusive handle on
// Windows, flock on Linux; it stays), the watchdog script, the confirmation the build on trial
// writes (healthy), the builds rolled back (bad, one SHA-256 per line) and the start of the name
// of each launch handed to the watchdog (launch, then the process id of the start that asked and a
// random part: Windows reuses process ids).
type updatePaths struct {
	old, fresh, trial, alive, lock, watchdog, healthy, bad, launch string
}

func updateFiles(executable string) updatePaths {
	return updatePaths{
		old: executable + ".old", fresh: executable + ".update-new", trial: executable + ".update-trial", alive: executable + ".update-alive",
		lock: executable + ".update-lock", watchdog: executable + ".update-watchdog", healthy: executable + ".update-healthy", bad: executable + ".update-bad",
		launch: executable + ".update-launch-",
	}
}

var (
	updateTrialLock sync.Mutex
	// The health marker the watchdog gave this process, taken out of its environment at startup.
	updateTrialMarker = takeUpdateTrialMarker()
)

func takeUpdateTrialMarker() string {
	marker, ok := os.LookupEnv(updateTrialEnv)
	if ok {
		os.Unsetenv(updateTrialEnv)
	}
	return marker
}

func init() {
	resumeUpdateTrial("", os.Args[1:])
}

// writeFileDurably writes a new file and flushes it to disk before it is renamed into place.
func writeFileDurably(path string, data []byte) error {
	file, err := os.OpenFile(path, os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0o644)
	if err != nil {
		return err
	}
	_, err = file.Write(data)
	if err == nil {
		err = file.Sync()
	}
	if closeErr := file.Close(); err == nil {
		err = closeErr
	}
	return err
}

// replaceFileDurably replaces path with data through a flushed temporary file and a rename: a
// crash leaves the old content or the new.
func replaceFileDurably(path string, data []byte) error {
	temporary := fmt.Sprintf("%s.%d.tmp", path, os.Getpid())
	os.Remove(temporary)
	err := writeFileDurably(temporary, data)
	if err == nil {
		err = os.Rename(temporary, path)
	}
	if err != nil {
		os.Remove(temporary)
		return err
	}
	return syncDirectory(filepath.Dir(path))
}

// syncFile flushes a file already written.
func syncFile(path string) error {
	file, err := os.OpenFile(path, os.O_RDWR, 0)
	if err != nil {
		return err
	}
	err = file.Sync()
	if closeErr := file.Close(); err == nil {
		err = closeErr
	}
	return err
}

// syncDirectory flushes a directory's entries (renames, new files) on Linux; Windows has no handle
// for it here (the watchdog renames write-through).
func syncDirectory(directory string) error {
	if runtime.GOOS == "windows" {
		return nil
	}
	dir, err := os.Open(directory)
	if err != nil {
		return err
	}
	err = dir.Sync()
	if closeErr := dir.Close(); err == nil {
		err = closeErr
	}
	return err
}

func recentlyTouched(path string) bool {
	info, err := os.Stat(path)
	return err == nil && time.Since(info.ModTime()) < updateWatchdogStale
}

func errOnTrial(executable string) error {
	return fmt.Errorf("an update of %s is on trial (installed with Rollback) or being installed: its watchdog keeps or rolls it back before another update can be installed", filepath.Base(executable))
}

// holdUpdateFiles holds the update files of executable for a change: a live heartbeat (so no start
// takes the record for one an install left behind), then the trial record, created exclusively
// with content; it fails while a trial, install or cleanup holds it.
func holdUpdateFiles(executable, content string) error {
	files := updateFiles(executable)
	if err := os.WriteFile(files.alive, nil, 0o644); err != nil {
		return err
	}
	err := writeFileDurably(files.trial, []byte(content))
	if errors.Is(err, os.ErrExist) {
		return errOnTrial(executable)
	}
	if err != nil {
		os.Remove(files.alive)
	}
	return err
}

// releaseUpdateFiles lets go of what holdUpdateFiles took.
func releaseUpdateFiles(executable string) {
	files := updateFiles(executable)
	os.Remove(files.trial)
	os.Remove(files.alive)
}

// assertNoTrial fails while an update of executable is on trial or being installed.
func assertNoTrial(executable string) error {
	if _, err := os.Stat(updateFiles(executable).trial); err == nil {
		return errOnTrial(executable)
	}
	return nil
}

// launchWatchdog starts the watchdog script beside executable: it waits for this process to exit,
// then takes over, and starts the app with args in directory. It fails when the watchdog cannot start.
func launchWatchdog(executable string, args []string, directory string) error {
	files := updateFiles(executable)
	env := make([]string, 0, len(os.Environ())+4)
	for _, entry := range os.Environ() {
		name, _, _ := strings.Cut(entry, "=")
		switch strings.ToUpper(name) {
		case updateTrialEnv, "TARVE_UPDATE_PARENT", "TARVE_UPDATE_SCRIPT", "TARVE_UPDATE_DIRECTORY", "TARVE_UPDATE_ARGUMENTS":
			continue
		}
		env = append(env, entry)
	}
	env = append(env, "TARVE_UPDATE_PARENT="+strconv.Itoa(os.Getpid()), "TARVE_UPDATE_SCRIPT="+files.watchdog, "TARVE_UPDATE_DIRECTORY="+directory)
	if runtime.GOOS == "windows" {
		env = append(env, "TARVE_UPDATE_ARGUMENTS="+windowsCommandLine(args))
		systemRoot := os.Getenv("SystemRoot")
		if systemRoot == "" {
			systemRoot = `C:\Windows`
		}
		powershell := filepath.Join(systemRoot, "System32", "WindowsPowerShell", "v1.0", "powershell.exe")
		command := exec.Command(powershell, "-NoProfile", "-NonInteractive", "-Command", updateWindowsLauncher)
		command.Env = env
		command.SysProcAttr = hiddenConsoleProcess()
		err := command.Run()
		var exit *exec.ExitError
		if errors.As(err, &exit) && exit.ExitCode() == 3 {
			return errors.New("Windows PowerShell runs in Constrained Language mode here (an application control policy), where the update watchdog cannot run: install without Rollback")
		}
		if err != nil {
			return fmt.Errorf("could not start the update watchdog (PowerShell): %w", err)
		}
		return nil
	}
	command := exec.Command("/bin/sh", append([]string{"-c", updateLinuxLauncher, "sh", files.watchdog}, args...)...)
	command.Env = env
	err := command.Run()
	var exit *exec.ExitError
	if errors.As(err, &exit) && exit.ExitCode() == 4 {
		return errors.New("the update watchdog needs flock and setsid (util-linux), which are not installed here: install without Rollback")
	}
	if err != nil {
		return fmt.Errorf("could not start the update watchdog (/bin/sh): %w", err)
	}
	return nil
}

// withoutWatchdog runs change while no watchdog can take the lock of executable's update (on
// Windows a shared handle keeps a watchdog's exclusive one out, elsewhere a shared flock); false,
// without running it, while a watchdog holds the lock. Two of these at once do not keep each other
// out.
func withoutWatchdog(executable string, change func()) (bool, error) {
	file, err := os.OpenFile(updateFiles(executable).lock, os.O_RDWR|os.O_CREATE|os.O_APPEND, 0o644)
	if lockBusy(err) {
		return false, nil
	}
	if err != nil {
		return false, err
	}
	defer file.Close()
	if locked, err := lockFile(file); !locked || err != nil {
		return false, err
	}
	change()
	return true, nil
}

// watchdogRuns reports whether a watchdog holds the lock of executable's update: it is alive,
// whatever its heartbeat says. False when the lock cannot be checked, as when none runs.
func watchdogRuns(executable string) bool {
	free, err := withoutWatchdog(executable, func() {})
	return !free && err == nil
}

// watchdogCloseSteps is how long an install waits for a watchdog to let go of the lock, in steps of
// 100 ms (600: 60 s): twice the 300 steps a watchdog waits for its parent before it reads the
// record, the longest it holds the lock beside another install's record (watchdogScript). Counted
// in steps as that wait is, it stretches as that one does on a loaded machine. As update-trial.ts.
const watchdogCloseSteps = 600

// waitWhileWatchdogRuns waits while a watchdog holds the lock of executable's update, rewriting the
// heartbeat every second meanwhile, as an install holding the update files does (copyFlushed); it
// returns at once when the lock is free or cannot be checked, as when none runs (watchdogRuns). An
// error when one still holds it after watchdogCloseSteps. A heartbeat it cannot rewrite does not
// end the wait: while the lock is held a start goes by whether the heartbeat is there, not by its
// age (resumeUpdateTrial).
func waitWhileWatchdogRuns(executable string) error {
	files := updateFiles(executable)
	for i := 1; watchdogRuns(executable); i++ {
		if i > watchdogCloseSteps {
			return fmt.Errorf("%s is still held after %d s, longer than the watchdog of an earlier update holds it while it closes: the update was undone, install it again later", filepath.Base(files.lock), watchdogCloseSteps/10)
		}
		time.Sleep(100 * time.Millisecond)
		if i%10 == 0 {
			os.WriteFile(files.alive, nil, 0o644)
		}
	}
	return nil
}

// endTrial ends a trial nothing can finish, keeping the executable in place: it drops the new build
// it did not swap in, the watchdog script, the confirmation, the launches a watchdog that is gone was
// handed (they do not start), and the heartbeat, then the record (`<exe>.old` stays for
// CleanupUpdate). False when a watchdog took the trial meanwhile.
func endTrial(executable string) (bool, error) {
	files := updateFiles(executable)
	paths := []string{files.fresh, files.watchdog, files.healthy}
	folder, prefix := filepath.Dir(executable), filepath.Base(files.launch)
	entries, err := os.ReadDir(folder)
	if err != nil {
		return false, err
	}
	for _, entry := range entries {
		if strings.HasPrefix(entry.Name(), prefix) {
			paths = append(paths, filepath.Join(folder, entry.Name()))
		}
	}
	paths = append(paths, files.alive, files.trial)
	return withoutWatchdog(executable, func() {
		for _, path := range paths {
			os.Remove(path)
		}
	})
}

// withdraw takes back a launch handed to the watchdog; false when the watchdog took it first (it is
// gone). Any other failure is an error.
func withdraw(request string) (bool, error) {
	if err := os.Rename(request, request+".tmp"); err != nil {
		if errors.Is(err, fs.ErrNotExist) {
			return false, nil
		}
		return false, err
	}
	os.Remove(request + ".tmp")
	return true, nil
}

// launchText is a launch handed to the watchdog: the working directory and the arguments, as a
// Windows command line (Windows) or as shell words the watchdog sources (Linux).
func launchText(args []string, directory string) string {
	if runtime.GOOS == "windows" {
		return directory + "\n" + windowsCommandLine(args)
	}
	var words strings.Builder
	for _, arg := range args {
		words.WriteString(" " + shellString(arg))
	}
	return "directory=" + shellString(directory) + "\nset --" + words.String() + "\n"
}

// handOver hands a start of executable with args in directory to the watchdog holding its lock,
// which starts it once the trial is decided (watchdogScript); false when no watchdog held the lock
// by then, or the one holding it has begun to close (its heartbeat is gone): the request is taken
// back, unless the watchdog took it first.
func handOver(executable string, args []string, directory string) (bool, error) {
	files := updateFiles(executable)
	random := make([]byte, 8)
	rand.Read(random)
	request := files.launch + strconv.Itoa(os.Getpid()) + "-" + hex.EncodeToString(random)
	file, err := os.OpenFile(request+".tmp", os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0o644)
	if err != nil {
		return false, err
	}
	_, err = file.WriteString(launchText(args, directory))
	if closeErr := file.Close(); err == nil {
		err = closeErr
	}
	if err != nil {
		os.Remove(request + ".tmp")
		return false, err
	}
	if err := os.Rename(request+".tmp", request); err != nil {
		os.Remove(request + ".tmp")
		return false, err
	}
	free, err := withoutWatchdog(executable, func() {})
	if err != nil {
		if withdrawn, withdrawErr := withdraw(request); withdrawErr != nil {
			return false, withdrawErr
		} else if !withdrawn {
			return true, nil
		}
		return false, err
	}
	if _, alive := os.Stat(files.alive); !free && alive == nil {
		return true, nil
	}
	withdrawn, err := withdraw(request)
	return !withdrawn && err == nil, err
}

// resumeUpdateTrial, at startup, while an update of executable is on trial: a start beside its
// live watchdog (another launch of the app) hands its arguments and working directory to it and
// exits with 0, so that no copy of the build on trial runs outside the watchdog's job or scope; the
// watchdog starts it once the trial is decided, with the watchdog's environment, without a console
// or standard streams, not elevated, and nobody sees its exit code. When the watchdog is gone,
// starts it again with them and exits; it finishes the swap, puts the build on trial again (or
// rolls it back when it failed before), starts the app and the launches the one gone was handed.
// When no watchdog can start, or the record is one an install or cleanup left when it was cut
// short, ends the trial (endTrial) and says so on stderr, or that it could not. A lock it cannot
// check counts as no watchdog (watchdogRuns). The start the watchdog made, what it starts, a start
// beside an install or cleanup and one beside a watchdog that has decided carry on.
func resumeUpdateTrial(executable string, args []string) {
	if runtime.GOOS != "windows" && runtime.GOOS != "linux" {
		return
	}
	executable, err := executableOr(executable)
	if err != nil {
		return
	}
	files := updateFiles(executable)
	if _, err := os.Stat(files.trial); err != nil || updateTrialMarker != "" {
		return
	}
	directory, _ := os.Getwd()
	var record string
	for {
		data, err := os.ReadFile(files.trial)
		if err != nil {
			return
		}
		record = strings.TrimSpace(string(data))
		if record != "" && os.Getenv(updateWatchedEnv) == record {
			return
		}
		if !watchdogRuns(executable) {
			if recentlyTouched(files.alive) {
				return
			}
			break
		}
		// The watchdog has decided and is closing: the build in place is the one it kept.
		if _, err := os.Stat(files.alive); err != nil {
			return
		}
		handed, err := handOver(executable, args, directory)
		if err != nil {
			fmt.Fprintf(os.Stderr, "Tarve: could not hand this start of %s to its update watchdog, starting outside it: %v\n", filepath.Base(executable), err)
			return
		}
		if handed {
			os.Exit(0)
		}
	}
	reason := "the install or cleanup that held it was cut short"
	if _, err := os.Stat(files.watchdog); err == nil && isDigest(record, true) {
		if err := launchWatchdog(executable, args, directory); err == nil {
			os.Exit(0)
		} else {
			reason = err.Error()
		}
	}
	if ended, err := endTrial(executable); err != nil {
		fmt.Fprintf(os.Stderr, "Tarve: the update trial of %s could not end without its watchdog (%s), keeping the build in place: %v\n", filepath.Base(executable), reason, err)
	} else if ended {
		fmt.Fprintf(os.Stderr, "Tarve: the update trial of %s ended without its watchdog, keeping the build in place: %s\n", filepath.Base(executable), reason)
	}
}
