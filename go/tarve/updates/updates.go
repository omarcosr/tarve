// Package updates makes Go apps update themselves, as @tarve/core's checkForUpdate /
// downloadUpdate / installUpdate / confirmUpdate (packages/core/src/updates.ts): the same signed
// latest.json `tarve release` writes, the same binary deltas (src/update-delta.ts) and the same
// rollback watchdog. Go executables run no app packs, so a manifest's packs are not read. It is a
// package of its own so that an app that does not update itself links none of it and runs none
// of its startup check.
package updates

import (
	"bufio"
	"bytes"
	"compress/gzip"
	"context"
	"crypto/ed25519"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"runtime"
	"strconv"
	"strings"
	"sync"
	"time"
	"unicode"
)

// UpdateDelta is a binary diff from an earlier build (From: that executable's SHA-256) to the artifact it belongs to.
type UpdateDelta struct {
	From   string `json:"from"`
	URL    string `json:"url"`
	SHA256 string `json:"sha256"`
	Size   int64  `json:"size"`
}

// UpdateArtifact is one downloadable build of a release, keyed by `<platform>-<arch>` (e.g. win32-x64).
type UpdateArtifact struct {
	URL    string        `json:"url"`
	SHA256 string        `json:"sha256"`
	Size   int64         `json:"size"`
	Deltas []UpdateDelta `json:"deltas,omitempty"`
}

// UpdateManifest is what `tarve release` signs.
type UpdateManifest struct {
	Name      string                    `json:"name,omitempty"`
	Version   string                    `json:"version"`
	Notes     string                    `json:"notes,omitempty"`
	PubDate   string                    `json:"pubDate"`
	Platforms map[string]UpdateArtifact `json:"platforms"`
}

// SignedUpdateManifest is the file served at the update URL: the manifest as signed text and its Ed25519 signature (base64).
type SignedUpdateManifest struct {
	Payload   string `json:"payload"`
	Signature string `json:"signature"`
}

// Update is a newer release for this platform, from CheckForUpdate.
type Update struct {
	URL            string
	SHA256         string
	Size           int64
	Deltas         []UpdateDelta
	Version        string
	CurrentVersion string
	Notes          string
	PubDate        string
	Platform       string
}

// CheckForUpdateOptions configures CheckForUpdate.
type CheckForUpdateOptions struct {
	// URL of the signed manifest (latest.json): HTTPS, or HTTP on localhost.
	URL string
	// PublicKey is the Ed25519 public key from `tarve keygen` (base64, 32 bytes).
	PublicKey string
	// CurrentVersion is this build's version (Go executables carry none of their own).
	CurrentVersion string
	// Platform defaults to UpdatePlatform().
	Platform string
	// Name rejects a manifest released under another name.
	Name string
	// AllowInsecure accepts plain HTTP from hosts other than localhost (the manifest is still signed).
	AllowInsecure bool
	// Executable is the installed executable (its rolled-back builds are skipped); defaults to os.Executable().
	Executable string
	Client     *http.Client
	Context    context.Context
}

// DownloadUpdateOptions configures DownloadUpdate.
type DownloadUpdateOptions struct {
	// Path to write; defaults to a hidden file beside the executable, so installing is a rename.
	Path string
	// NoDelta always downloads the whole executable instead of rebuilding it from a delta.
	NoDelta bool
	// Executable a delta applies to; defaults to os.Executable().
	Executable    string
	AllowInsecure bool
	// OnProgress gets the bytes of what is being downloaded: the delta, or the whole executable.
	OnProgress func(received, total int64)
	Client     *http.Client
	Context    context.Context
}

// InstallUpdateOptions configures InstallUpdate.
type InstallUpdateOptions struct {
	// Executable to replace; defaults to os.Executable().
	Executable string
	// NoRestart only swaps the executable; by default the new version starts and this process exits.
	NoRestart bool
	// Args for the new version; defaults to os.Args[1:].
	Args []string
	// Rollback keeps this version as `<exe>.old` and restores it when the new one exits with an
	// error or does not call ConfirmUpdate within RollbackTimeout (default 30 s, a whole number of
	// milliseconds) of starting; that build is then skipped by CheckForUpdate. Windows and Linux;
	// an error on other systems.
	Rollback        bool
	RollbackTimeout time.Duration
}

const (
	maxManifestBytes = 1 << 20
	deltaMagic       = "TARVEDLT"
	deltaChunk       = 256 * 1024
)

// Compiled on first use: an app that never checks for updates pays nothing at startup.
var updateVersionPattern = sync.OnceValue(func() *regexp.Regexp {
	return regexp.MustCompile(`^v?\d+(\.\d+){0,3}(-[0-9A-Za-z-]+(\.[0-9A-Za-z-]+)*)?(\+[0-9A-Za-z-]+(\.[0-9A-Za-z-]+)*)?$`)
})

// isDigest reports whether s is a SHA-256 in hex (lowercase only when lower).
func isDigest(s string, lower bool) bool {
	if len(s) != 64 {
		return false
	}
	for i := 0; i < len(s); i++ {
		c := s[i]
		if !('0' <= c && c <= '9' || 'a' <= c && c <= 'f' || !lower && 'A' <= c && c <= 'F') {
			return false
		}
	}
	return true
}

// isDigits reports whether s is one or more ASCII digits.
func isDigits(s string) bool {
	for i := 0; i < len(s); i++ {
		if s[i] < '0' || s[i] > '9' {
			return false
		}
	}
	return s != ""
}

// isUpdatePlatform reports whether s is `win32-x64` style: lowercase letters and digits on both sides of one hyphen.
func isUpdatePlatform(s string) bool {
	plain := func(part string) bool {
		for i := 0; i < len(part); i++ {
			if c := part[i]; !('a' <= c && c <= 'z' || '0' <= c && c <= '9') {
				return false
			}
		}
		return part != ""
	}
	system, arch, ok := strings.Cut(s, "-")
	return ok && plain(system) && plain(arch)
}

// UpdatePlatform is this process's platform as releases name it: win32-x64, linux-x64, darwin-arm64.
func UpdatePlatform() string {
	system := runtime.GOOS
	if system == "windows" {
		system = "win32"
	}
	arch := runtime.GOARCH
	switch arch {
	case "amd64":
		arch = "x64"
	case "386":
		arch = "ia32"
	}
	return system + "-" + arch
}

// IsValidVersion reports whether version is `1.2.3`, `v1.2` or `1.0.0-beta.1+build.5` style.
func IsValidVersion(version string) bool {
	return len(version) <= 128 && updateVersionPattern().MatchString(version)
}

// CompareVersions orders versions as @tarve/core does: numeric core, a pre-release before its release.
func CompareVersions(a, b string) int {
	parse := func(v string) ([]int, string, bool) {
		v = strings.TrimPrefix(strings.TrimSpace(v), "v")
		v, _, _ = strings.Cut(v, "+")
		core, pre, hasPre := strings.Cut(v, "-")
		var numbers []int
		for _, part := range strings.Split(core, ".") {
			n, _ := strconv.Atoi(part)
			numbers = append(numbers, n)
		}
		return numbers, pre, hasPre
	}
	x, xp, xHas := parse(a)
	y, yp, yHas := parse(b)
	for i := 0; i < max(len(x), len(y)); i++ {
		var l, r int
		if i < len(x) {
			l = x[i]
		}
		if i < len(y) {
			r = y[i]
		}
		if l != r {
			return sign(l - r)
		}
	}
	if xHas == yHas && xp == yp {
		return 0
	}
	if !xHas {
		return 1
	}
	if !yHas {
		return -1
	}
	xs, ys := strings.Split(xp, "."), strings.Split(yp, ".")
	for i := 0; i < max(len(xs), len(ys)); i++ {
		if i >= len(xs) {
			return -1
		}
		if i >= len(ys) {
			return 1
		}
		l, r := xs[i], ys[i]
		ln, rn := isDigits(l), isDigits(r)
		switch {
		case ln && rn:
			li, _ := strconv.Atoi(l)
			ri, _ := strconv.Atoi(r)
			if li != ri {
				return sign(li - ri)
			}
		case ln:
			return -1
		case rn:
			return 1
		case l != r:
			return strings.Compare(l, r)
		}
	}
	return 0
}

func sign(n int) int {
	if n < 0 {
		return -1
	}
	if n > 0 {
		return 1
	}
	return 0
}

// isLoopback: localhost, ::1 or 127.<n>.<n>.<n>, as updates.ts accepts.
func isLoopback(host string) bool {
	host = strings.ToLower(host)
	if host == "localhost" || host == "::1" {
		return true
	}
	parts := strings.Split(host, ".")
	return len(parts) == 4 && parts[0] == "127" && isDigits(parts[1]) && isDigits(parts[2]) && isDigits(parts[3])
}

func assertUpdateURL(raw string, allowInsecure bool) (*url.URL, error) {
	parsed, err := url.Parse(raw)
	if err != nil || parsed.Scheme == "" || parsed.Host == "" {
		return nil, fmt.Errorf("invalid update URL: %s", raw)
	}
	if parsed.Scheme == "https" || (parsed.Scheme == "http" && (allowInsecure || isLoopback(parsed.Hostname()))) {
		return parsed, nil
	}
	return nil, fmt.Errorf("update URL must use HTTPS: %s", raw)
}

func invalidManifest(reason string) error {
	return fmt.Errorf("invalid update manifest: %s", reason)
}

func validateArtifact(a UpdateArtifact, at string) error {
	if a.URL == "" {
		return invalidManifest(at + ".url")
	}
	if !isDigest(a.SHA256, false) {
		return invalidManifest(at + ".sha256")
	}
	if a.Size <= 0 {
		return invalidManifest(at + ".size")
	}
	for i, delta := range a.Deltas {
		where := fmt.Sprintf("%s.deltas[%d]", at, i)
		if err := validateArtifact(UpdateArtifact{URL: delta.URL, SHA256: delta.SHA256, Size: delta.Size}, where); err != nil {
			return err
		}
		if !isDigest(delta.From, true) {
			return invalidManifest(where + ".from")
		}
	}
	return nil
}

// VerifyUpdateManifest checks the signature with publicKey and the manifest's shape.
func VerifyUpdateManifest(signed SignedUpdateManifest, publicKey string) (*UpdateManifest, error) {
	if len(signed.Payload) > maxManifestBytes {
		return nil, invalidManifest("too large")
	}
	key, err := base64.StdEncoding.DecodeString(strings.TrimSpace(publicKey))
	if err != nil || len(key) != ed25519.PublicKeySize {
		return nil, errors.New("update public key must be 32 bytes of base64 (tarve keygen)")
	}
	signature, err := base64.StdEncoding.DecodeString(signed.Signature)
	if err != nil || len(signature) != ed25519.SignatureSize || !ed25519.Verify(key, []byte(signed.Payload), signature) {
		return nil, errors.New("update manifest signature is invalid")
	}
	var manifest UpdateManifest
	if err := json.Unmarshal([]byte(signed.Payload), &manifest); err != nil {
		return nil, invalidManifest("payload is not JSON")
	}
	if !IsValidVersion(manifest.Version) {
		return nil, invalidManifest("version")
	}
	if _, err := time.Parse(time.RFC3339Nano, manifest.PubDate); err != nil {
		return nil, invalidManifest("pubDate")
	}
	if manifest.Platforms == nil {
		return nil, invalidManifest("platforms")
	}
	for platform, artifact := range manifest.Platforms {
		if !isUpdatePlatform(platform) {
			return nil, invalidManifest("platform " + platform)
		}
		if err := validateArtifact(artifact, "platforms."+platform); err != nil {
			return nil, err
		}
	}
	return &manifest, nil
}

func executableOr(path string) (string, error) {
	if path != "" {
		return path, nil
	}
	return os.Executable()
}

func httpClient(client *http.Client) *http.Client {
	if client != nil {
		return client
	}
	return http.DefaultClient
}

func contextOr(ctx context.Context) context.Context {
	if ctx != nil {
		return ctx
	}
	return context.Background()
}

// failedBuilds are the SHA-256s of the builds rollbacks restored executable from (`<exe>.update-bad`, one per line).
func failedBuilds(executable string) map[string]bool {
	failed := map[string]bool{}
	data, err := os.ReadFile(updateFiles(executable).bad)
	if err != nil {
		return failed
	}
	for _, line := range strings.Split(string(data), "\n") {
		if line = strings.ToLower(strings.TrimSpace(line)); isDigest(line, true) {
			failed[line] = true
		}
	}
	return failed
}

// CheckForUpdate fetches and verifies the manifest and returns the newer release for this platform, or nil.
func CheckForUpdate(options CheckForUpdateOptions) (*Update, error) {
	executable, err := executableOr(options.Executable)
	if err != nil {
		return nil, err
	}
	CleanupUpdate(executable)
	if options.CurrentVersion == "" {
		return nil, errors.New("CheckForUpdate needs CurrentVersion")
	}
	if !IsValidVersion(options.CurrentVersion) {
		return nil, fmt.Errorf("invalid current version: %s", options.CurrentVersion)
	}
	if _, err := assertUpdateURL(options.URL, options.AllowInsecure); err != nil {
		return nil, err
	}
	request, err := http.NewRequestWithContext(contextOr(options.Context), http.MethodGet, options.URL, nil)
	if err != nil {
		return nil, err
	}
	request.Header.Set("Accept", "application/json")
	response, err := httpClient(options.Client).Do(request)
	if err != nil {
		return nil, err
	}
	defer response.Body.Close()
	if response.StatusCode < 200 || response.StatusCode > 299 {
		return nil, fmt.Errorf("update check failed: HTTP %d", response.StatusCode)
	}
	body, err := io.ReadAll(io.LimitReader(response.Body, maxManifestBytes*2+1))
	if err != nil {
		return nil, err
	}
	if len(body) > maxManifestBytes*2 {
		return nil, invalidManifest("too large")
	}
	var signed SignedUpdateManifest
	if err := json.Unmarshal(body, &signed); err != nil {
		return nil, invalidManifest("not JSON")
	}
	manifest, err := VerifyUpdateManifest(signed, options.PublicKey)
	if err != nil {
		return nil, err
	}
	if manifest.Name != "" && options.Name != "" && manifest.Name != options.Name {
		return nil, fmt.Errorf("update manifest is for %s, not %s", manifest.Name, options.Name)
	}
	if CompareVersions(manifest.Version, options.CurrentVersion) <= 0 {
		return nil, nil
	}
	platform := options.Platform
	if platform == "" {
		platform = UpdatePlatform()
	}
	artifact, ok := manifest.Platforms[platform]
	if !ok {
		return nil, nil
	}
	if failedBuilds(executable)[strings.ToLower(artifact.SHA256)] {
		return nil, nil
	}
	base := response.Request.URL
	resolve := func(ref string) (string, error) {
		target, err := base.Parse(ref)
		if err != nil {
			return "", fmt.Errorf("invalid update URL: %s", ref)
		}
		if _, err := assertUpdateURL(target.String(), options.AllowInsecure); err != nil {
			return "", err
		}
		return target.String(), nil
	}
	update := &Update{SHA256: artifact.SHA256, Size: artifact.Size, Version: manifest.Version, CurrentVersion: options.CurrentVersion, Notes: manifest.Notes, PubDate: manifest.PubDate, Platform: platform}
	if update.URL, err = resolve(artifact.URL); err != nil {
		return nil, err
	}
	for _, delta := range artifact.Deltas {
		if delta.URL, err = resolve(delta.URL); err != nil {
			return nil, err
		}
		update.Deltas = append(update.Deltas, delta)
	}
	return update, nil
}

// looksExecutable reports whether head (a file's first bytes) starts like an executable for platform.
func looksExecutable(head []byte, platform string) bool {
	switch {
	case strings.HasPrefix(platform, "win32-"):
		return bytes.HasPrefix(head, []byte("MZ"))
	case strings.HasPrefix(platform, "linux-"):
		return bytes.HasPrefix(head, []byte("\x7fELF"))
	case strings.HasPrefix(platform, "darwin-"):
		for _, magic := range [][]byte{{0xcf, 0xfa, 0xed, 0xfe}, {0xce, 0xfa, 0xed, 0xfe}, {0xca, 0xfe, 0xba, 0xbe}, {0xbe, 0xba, 0xfe, 0xca}} {
			if bytes.HasPrefix(head, magic) {
				return true
			}
		}
		return false
	}
	return true
}

func fileHead(path string, n int) []byte {
	file, err := os.Open(path)
	if err != nil {
		return nil
	}
	defer file.Close()
	head := make([]byte, n)
	count, _ := io.ReadFull(file, head)
	return head[:count]
}

func sha256File(path string) (string, error) {
	file, err := os.Open(path)
	if err != nil {
		return "", err
	}
	defer file.Close()
	hash := sha256.New()
	if _, err := io.Copy(hash, file); err != nil {
		return "", err
	}
	return hex.EncodeToString(hash.Sum(nil)), nil
}

// DownloadUpdate downloads the update (or rebuilds it from a delta for the installed executable),
// checking its size, SHA-256 and executable format, and returns the file's path.
func DownloadUpdate(update *Update, options DownloadUpdateOptions) (string, error) {
	if update == nil || update.Size <= 0 || !isDigest(update.SHA256, false) {
		return "", errors.New("invalid update: size and sha256 come from CheckForUpdate")
	}
	if _, err := assertUpdateURL(update.URL, options.AllowInsecure); err != nil {
		return "", err
	}
	executable, err := executableOr(options.Executable)
	if err != nil {
		return "", err
	}
	path := options.Path
	if path == "" {
		path = filepath.Join(filepath.Dir(executable), "."+filepath.Base(executable)+"."+update.Version+".download")
	}
	if len(update.Deltas) > 0 && !options.NoDelta {
		if built, err := downloadDelta(update, executable, path, options); err == nil && built {
			return path, nil
		}
	}
	if err := fetchVerified(update.URL, path, update.Size, update.SHA256, options); err != nil {
		return "", err
	}
	if !looksExecutable(fileHead(path, 4), update.Platform) {
		os.Remove(path)
		return "", fmt.Errorf("update download is not a %s executable", update.Platform)
	}
	return path, nil
}

// downloadDelta rebuilds the executable at path from the delta for the installed one; false when
// there is none (or it is not smaller), an error when it is bad (the caller downloads the whole file).
func downloadDelta(update *Update, executable, path string, options DownloadUpdateOptions) (bool, error) {
	from, err := sha256File(executable)
	if err != nil {
		return false, err
	}
	var delta *UpdateDelta
	for i := range update.Deltas {
		if update.Deltas[i].From == from && update.Deltas[i].Size < update.Size {
			delta = &update.Deltas[i]
			break
		}
	}
	if delta == nil {
		return false, nil
	}
	if _, err := assertUpdateURL(delta.URL, options.AllowInsecure); err != nil {
		return false, err
	}
	download := path + ".delta"
	defer os.Remove(download)
	if err := fetchVerified(delta.URL, download, delta.Size, delta.SHA256, options); err != nil {
		return false, err
	}
	built, err := applyUpdateDelta(executable, download, path, update.Size)
	if err == nil && built != strings.ToLower(update.SHA256) {
		err = errors.New("the executable rebuilt from the delta failed its SHA-256 check")
	}
	if err == nil && !looksExecutable(fileHead(path, 4), update.Platform) {
		err = fmt.Errorf("the rebuilt update is not a %s executable", update.Platform)
	}
	if err != nil {
		os.Remove(path)
		return false, err
	}
	return true, nil
}

// fetchVerified streams url to path, checking its length and SHA-256; the file is removed when they are wrong.
func fetchVerified(raw, path string, size int64, digest string, options DownloadUpdateOptions) (err error) {
	request, err := http.NewRequestWithContext(contextOr(options.Context), http.MethodGet, raw, nil)
	if err != nil {
		return err
	}
	response, err := httpClient(options.Client).Do(request)
	if err != nil {
		return err
	}
	defer response.Body.Close()
	if response.StatusCode < 200 || response.StatusCode > 299 {
		return fmt.Errorf("update download failed: HTTP %d", response.StatusCode)
	}
	if response.ContentLength >= 0 && response.Header.Get("Content-Encoding") == "" && response.ContentLength != size {
		return fmt.Errorf("update download is %d bytes, the manifest says %d", response.ContentLength, size)
	}
	out, err := os.OpenFile(path, os.O_CREATE|os.O_TRUNC|os.O_WRONLY, 0o755)
	if err != nil {
		return err
	}
	defer func() {
		if closeErr := out.Close(); err == nil {
			err = closeErr
		}
		if err != nil {
			os.Remove(path)
		}
	}()
	hash := sha256.New()
	buffer := make([]byte, 64*1024)
	var received int64
	for {
		n, readErr := response.Body.Read(buffer)
		if n > 0 {
			received += int64(n)
			if received > size {
				return errors.New("update download is larger than the manifest says")
			}
			hash.Write(buffer[:n])
			if _, err := out.Write(buffer[:n]); err != nil {
				return err
			}
			if options.OnProgress != nil {
				options.OnProgress(received, size)
			}
		}
		if readErr == io.EOF {
			break
		}
		if readErr != nil {
			return readErr
		}
	}
	if received != size {
		return errors.New("update download is incomplete")
	}
	if hex.EncodeToString(hash.Sum(nil)) != strings.ToLower(digest) {
		return errors.New("update download failed its SHA-256 check")
	}
	// On disk before anything renames it into place.
	return out.Sync()
}

var errDeltaTooLarge = errors.New("update delta unpacks to more than its target size allows")

// boundedReader fails once more than left bytes came through.
type boundedReader struct {
	source io.Reader
	left   int64
}

func (r *boundedReader) Read(p []byte) (int, error) {
	n, err := r.source.Read(p)
	if r.left -= int64(n); r.left < 0 {
		return 0, errDeltaTooLarge
	}
	return n, err
}

// deltaError names what a failed read of the unpacked delta means: it ended, it unpacks to too
// much, or the gzip itself is bad.
func deltaError(err error) error {
	switch {
	case errors.Is(err, errDeltaTooLarge):
		return errDeltaTooLarge
	case err == io.EOF:
		return errors.New("update delta is truncated")
	}
	return errors.New("update delta is not valid gzip")
}

// applyUpdateDelta rebuilds the new executable at output from the installed base and the gzipped
// delta file (the format of packages/core/src/update-delta.ts), a chunk at a time, and returns the
// SHA-256 of what it wrote, flushed to disk. targetSize is the size the signed release gives the
// executable: a delta building anything else, reading past the end of base, holding an operation
// of no length or more than that size calls for, or malformed is refused (and whatever was written
// is left for the caller to remove).
func applyUpdateDelta(base, delta, output string, targetSize int64) (string, error) {
	input, err := os.Open(base)
	if err != nil {
		return "", err
	}
	defer input.Close()
	info, err := input.Stat()
	if err != nil {
		return "", err
	}
	baseSize := info.Size()
	file, err := os.Open(delta)
	if err != nil {
		return "", err
	}
	defer file.Close()
	unpacked, err := gzip.NewReader(bufio.NewReaderSize(file, deltaChunk))
	if err != nil {
		return "", errors.New("update delta is not valid gzip")
	}
	// Literal bytes take one byte each and an operation a few more: twice the target and some
	// slack is more than any delta tarve release writes.
	stream := bufio.NewReaderSize(&boundedReader{source: unpacked, left: targetSize*2 + 1<<20}, deltaChunk)
	number := func() (int64, error) {
		var value, scale int64 = 0, 1
		for {
			b, err := stream.ReadByte()
			if err != nil {
				return 0, deltaError(err)
			}
			value += int64(b&0x7f) * scale
			if b < 0x80 {
				return value, nil
			}
			if scale *= 128; scale > 1<<53 {
				return 0, errors.New("update delta holds an invalid number")
			}
		}
	}
	magic := make([]byte, 9)
	for i := range magic {
		if magic[i], err = stream.ReadByte(); err != nil {
			return "", deltaError(err)
		}
	}
	if string(magic[:8]) != deltaMagic || magic[8] != 1 {
		return "", errors.New("not a Tarve update delta")
	}
	declared, err := number()
	if err != nil {
		return "", err
	}
	if declared != targetSize {
		return "", fmt.Errorf("update delta builds %d bytes, the release's executable has %d", declared, targetSize)
	}
	out, err := os.OpenFile(output, os.O_CREATE|os.O_TRUNC|os.O_WRONLY, 0o755)
	if err != nil {
		return "", err
	}
	defer out.Close()
	hash := sha256.New()
	writer := io.MultiWriter(out, hash)
	literal := make([]byte, deltaChunk)
	var written int64
	for {
		op, err := number()
		if err != nil {
			return "", err
		}
		if op == 0 {
			break
		}
		if op != 1 && op != 2 {
			return "", fmt.Errorf("update delta has an unknown operation %d", op)
		}
		var offset int64
		if op == 1 {
			if offset, err = number(); err != nil {
				return "", err
			}
		}
		length, err := number()
		if err != nil {
			return "", err
		}
		if length == 0 {
			return "", errors.New("update delta holds an operation of no length")
		}
		if length > targetSize-written {
			return "", errors.New("update delta writes past the release's executable size")
		}
		if op == 1 {
			if offset > baseSize || length > baseSize-offset {
				return "", errors.New("update delta reads past the installed executable")
			}
			if _, err := io.CopyN(writer, io.NewSectionReader(input, offset, length), length); err != nil {
				if err == io.EOF {
					return "", errors.New("the installed executable is shorter than it was")
				}
				return "", err
			}
		} else {
			for left := length; left > 0; {
				n, err := stream.Read(literal[:min(left, int64(len(literal)))])
				if n > 0 {
					if _, err := writer.Write(literal[:n]); err != nil {
						return "", err
					}
					left -= int64(n)
				}
				if err != nil && left > 0 {
					return "", deltaError(err)
				}
			}
		}
		written += length
	}
	if _, err := stream.ReadByte(); err != io.EOF {
		if err == nil {
			return "", errors.New("update delta has data after its end")
		}
		return "", deltaError(err)
	}
	if written != targetSize {
		return "", errors.New("update delta is incomplete")
	}
	if err := out.Sync(); err != nil {
		return "", err
	}
	return hex.EncodeToString(hash.Sum(nil)), nil
}

// canWrite reports whether executable and its folder are writable (an install that can update
// itself). The running executable cannot be opened for writing on Windows: its access is checked.
func canWrite(executable string) bool {
	probe, err := os.CreateTemp(filepath.Dir(executable), ".tarve-write-*")
	if err != nil {
		return false
	}
	probe.Close()
	os.Remove(probe.Name())
	return writable(executable)
}

// moveFile renames, or copies (flushed to disk, keeping alive fresh: copyFileDurably) then renames
// when from is on another volume.
func moveFile(from, to, alive string) error {
	if err := os.Rename(from, to); err == nil {
		return syncDirectory(filepath.Dir(to))
	}
	staged := fmt.Sprintf("%s.%d.staged", to, os.Getpid())
	err := copyFileDurably(from, staged, alive)
	if err == nil {
		err = os.Rename(staged, to)
	}
	if err != nil {
		os.Remove(staged)
		return err
	}
	os.Remove(from)
	return syncDirectory(filepath.Dir(to))
}

// InstallUpdate swaps the executable for file (keeping the running one as `<exe>.old`) and, by
// default, starts the new version and exits this process.
func InstallUpdate(file string, options InstallUpdateOptions) error {
	executable, err := executableOr(options.Executable)
	if err != nil {
		return err
	}
	if info, err := os.Stat(file); err != nil || !info.Mode().IsRegular() || info.Size() == 0 {
		return fmt.Errorf("update file not found or empty: %s", file)
	}
	if !looksExecutable(fileHead(file, 4), UpdatePlatform()) {
		return fmt.Errorf("%s is not an executable for %s", file, UpdatePlatform())
	}
	if !canWrite(executable) {
		return fmt.Errorf("cannot write %s: update it with the installer or package manager that installed it", executable)
	}
	if err := assertNoTrial(executable); err != nil {
		return err
	}
	args := options.Args
	if args == nil {
		args = os.Args[1:]
	}
	if options.Rollback {
		return installWithRollback(file, executable, args, options)
	}
	if err := swapExecutable(file, executable); err != nil {
		return err
	}
	if options.NoRestart {
		return nil
	}
	command := exec.Command(executable, args...)
	command.SysProcAttr = detachedProcess()
	if err := command.Start(); err != nil {
		return err
	}
	os.Exit(0)
	return nil
}

// swapExecutable puts file in place of executable (Windows keeps the running one as `<exe>.old`),
// under the same hold as a rollback install on Windows and Linux: neither removes the other's
// `<exe>.old`.
func swapExecutable(file, executable string) error {
	held := runtime.GOOS == "windows" || runtime.GOOS == "linux"
	if held {
		if err := holdUpdateFiles(executable, "install\n"); err != nil {
			return err
		}
		defer releaseUpdateFiles(executable)
	}
	files := updateFiles(executable)
	old, alive := files.old, ""
	if held {
		alive = files.alive
	}
	os.Remove(old)
	if runtime.GOOS == "windows" {
		if err := os.Rename(executable, old); err != nil {
			return err
		}
		if err := moveFile(file, executable, alive); err != nil {
			os.Rename(old, executable)
			return err
		}
		return nil
	}
	if err := moveFile(file, executable, alive); err != nil {
		return err
	}
	return os.Chmod(executable, 0o755)
}

// isJSSpace reports whether r is white space or a line terminator to JavaScript (a regexp's \s),
// so that windowsCommandLine quotes what updates.ts quotes.
func isJSSpace(r rune) bool {
	switch r {
	case '\t', '\n', '\v', '\f', '\r', '\u2028', '\u2029', '\ufeff':
		return true
	}
	return unicode.Is(unicode.Zs, r)
}

// windowsCommandLine quotes args as CommandLineToArgvW reads them, the same way updates.ts does.
func windowsCommandLine(args []string) string {
	quoted := make([]string, len(args))
	for i, arg := range args {
		if arg != "" && !strings.ContainsFunc(arg, func(r rune) bool { return r == '"' || isJSSpace(r) }) {
			quoted[i] = arg
			continue
		}
		var out strings.Builder
		out.WriteByte('"')
		slashes := 0
		for _, r := range arg {
			switch r {
			case '\\':
				slashes++
				continue
			case '"':
				out.WriteString(strings.Repeat(`\`, slashes*2) + `\"`)
			default:
				out.WriteString(strings.Repeat(`\`, slashes))
				out.WriteRune(r)
			}
			slashes = 0
		}
		out.WriteString(strings.Repeat(`\`, slashes*2) + `"`)
		quoted[i] = out.String()
	}
	return strings.Join(quoted, " ")
}

// powershellString is a PowerShell single-quoted literal (PowerShell also reads the typographic quotes as quotes).
func powershellString(value string) string {
	var out strings.Builder
	out.WriteByte('\'')
	for _, r := range value {
		out.WriteRune(r)
		if r == '\'' || r == '\u2018' || r == '\u2019' || r == '\u201a' || r == '\u201b' {
			out.WriteRune(r)
		}
	}
	out.WriteByte('\'')
	return out.String()
}

// shellString is a POSIX shell single-quoted literal.
func shellString(value string) string {
	return "'" + strings.ReplaceAll(value, "'", `'\''`) + "'"
}

// installWithRollback records the build on trial (the record also holds the update's files,
// holdUpdateFiles), puts its watchdog script in place, keeps the running executable as `<exe>.old`
// (a hard link, or a copy) and stages the new one as `<exe>.update-new`, all flushed to disk, then
// starts the watchdog (watchdogScript) for when this process exits, once the watchdog of the trial
// before, should it still be closing, has let go of the lock (waitWhileWatchdogRuns); the same
// steps and files as @tarve/core's installUpdate with `rollback`. Should any step fail, the trial is
// undone and the error returned, unless a watchdog of the trial before ended it meanwhile; should
// the process be cut short, the next start finishes the trial or ends it.
func installWithRollback(file, executable string, args []string, options InstallUpdateOptions) (err error) {
	timeout := options.RollbackTimeout
	if timeout == 0 {
		timeout = 30 * time.Second
	}
	if timeout < time.Millisecond || timeout%time.Millisecond != 0 {
		return fmt.Errorf("invalid RollbackTimeout %v: a whole number of milliseconds, at least 1 ms", timeout)
	}
	if options.NoRestart {
		return errors.New("InstallUpdate's Rollback starts the new version itself: it cannot be combined with NoRestart")
	}
	if runtime.GOOS != "windows" && runtime.GOOS != "linux" {
		return fmt.Errorf("update rollback is not supported on %s: install without Rollback", runtime.GOOS)
	}
	files := updateFiles(executable)
	digest, err := sha256File(file)
	if err != nil {
		return err
	}
	// Ready before the record, so that the record never names a build without its watchdog script.
	script := fmt.Sprintf("%s.%d.tmp", files.watchdog, os.Getpid())
	os.Remove(script)
	if err := writeFileDurably(script, []byte(watchdogScript(executable, digest, timeout.Milliseconds()))); err != nil {
		return err
	}
	if err := holdUpdateFiles(executable, digest+"\n"); err != nil {
		os.Remove(script)
		return err
	}
	staged, ended := false, false
	defer func() {
		if err == nil || ended {
			return
		}
		os.Remove(files.trial)
		if staged {
			os.Rename(files.fresh, file)
		}
		for _, path := range []string{files.fresh, files.watchdog, script, files.old, files.old + ".tmp", files.alive} {
			os.Remove(path)
		}
	}()
	if err := os.Rename(script, files.watchdog); err != nil {
		return err
	}
	if err := syncDirectory(filepath.Dir(executable)); err != nil {
		return err
	}
	// What a finished update left.
	for _, path := range []string{files.fresh, files.healthy, files.old} {
		os.Remove(path)
	}
	if err := os.Link(executable, files.old); err != nil {
		if err := copyFileDurably(executable, files.old+".tmp", files.alive); err != nil {
			return err
		}
		if err := os.Rename(files.old+".tmp", files.old); err != nil {
			return err
		}
	}
	if err := moveFile(file, files.fresh, files.alive); err != nil {
		return err
	}
	staged = true
	if runtime.GOOS != "windows" {
		if err := os.Chmod(files.fresh, 0o755); err != nil {
			return err
		}
	}
	// A watchdog holding the lock beside this record is one of the trial before: closing, it has
	// started its launches, and one handed to it now would never start. Another one of that trial
	// that takes the lock meanwhile finds this record not its own and ends this trial (watchdogScript),
	// leaving nothing of this install's to launch or undo.
	if err := waitWhileWatchdogRuns(executable); err != nil {
		return err
	}
	record, _ := os.ReadFile(files.trial)
	_, missing := os.Stat(files.fresh)
	ended = string(record) != digest+"\n" || missing != nil
	if ended {
		return fmt.Errorf("the watchdog of an earlier update of %s ended this update's trial while the install waited for it to close: install it again", filepath.Base(executable))
	}
	directory, _ := os.Getwd()
	if err := launchWatchdog(executable, args, directory); err != nil {
		return err
	}
	os.Exit(0)
	return nil
}

// copyFileDurably copies from to a new file to, flushed to disk, keeping alive fresh meanwhile
// (copyFlushed).
func copyFileDurably(from, to, alive string) error {
	source, err := os.Open(from)
	if err != nil {
		return err
	}
	defer source.Close()
	target, err := os.OpenFile(to, os.O_CREATE|os.O_TRUNC|os.O_WRONLY, 0o755)
	if err != nil {
		return err
	}
	err = copyFlushed(target, source, alive)
	if closeErr := target.Close(); err == nil {
		err = closeErr
	}
	return err
}

// copyFlushed copies source to target and flushes it. With alive (the heartbeat of the install
// holding the update files) it rewrites the heartbeat as it starts and after each flush, flushing
// every 4 MiB or once 2 s have passed since the last beat, whichever comes first, and at the end.
// The heartbeat is then never older than about 2 s plus the time the disk takes to write 4 MiB:
// within updateWatchdogStale (10 s) on a disk writing at least 0.6 MB/s (4 MiB in 7 s), so that a
// slow copy (no hard links on FAT32 or exFAT, another drive) does not make the install look
// abandoned to a start. On a slower disk it can.
func copyFlushed(target interface {
	io.Writer
	Sync() error
}, source io.Reader, alive string) error {
	var beat time.Time
	beatNow := func() {
		if alive != "" {
			os.WriteFile(alive, nil, 0o644)
			beat = time.Now()
		}
	}
	beatNow()
	chunk := make([]byte, 1<<20)
	unflushed := 0
	for {
		n, err := source.Read(chunk)
		if n > 0 {
			if _, err := target.Write(chunk[:n]); err != nil {
				return err
			}
			unflushed += n
			if alive != "" && (unflushed >= 4<<20 || time.Since(beat) >= 2*time.Second) {
				if err := target.Sync(); err != nil {
					return err
				}
				unflushed = 0
				beatNow()
			}
		}
		if err == io.EOF {
			break
		}
		if err != nil {
			return err
		}
	}
	if err := target.Sync(); err != nil {
		return err
	}
	beatNow()
	return nil
}

// watchdogScript is the rollback watchdog of executable for the build with SHA-256 sha256, byte for
// byte the script updates.ts writes (see watchdogScript there for its steps), saved beside it and
// run by Windows PowerShell or /bin/sh once the process that started it (TARVE_UPDATE_PARENT)
// exits, with that process's arguments and working directory.
func watchdogScript(executable, sha256 string, timeoutMs int64) string {
	if runtime.GOOS == "windows" {
		q := powershellString
		return strings.Join([]string{
			`$ErrorActionPreference = 'Stop'`,
			fmt.Sprintf("$exe = %s; $sha = %s; $timeoutMs = %d", q(executable), q(sha256), timeoutMs),
			`$old = $exe + '.old'; $fresh = $exe + '.update-new'; $trial = $exe + '.update-trial'; $alive = $exe + '.update-alive'`,
			`$lock = $exe + '.update-lock'; $watchdog = $exe + '.update-watchdog'; $healthy = $exe + '.update-healthy'; $bad = $exe + '.update-bad'`,
			`$parent = [int]$env:TARVE_UPDATE_PARENT; $arguments = [string]$env:TARVE_UPDATE_ARGUMENTS; $directory = [string]$env:TARVE_UPDATE_DIRECTORY`,
			`Remove-Item Env:\TARVE_UPDATE_PARENT, Env:\TARVE_UPDATE_SCRIPT, Env:\TARVE_UPDATE_TRIAL, Env:\TARVE_UPDATE_WATCHED, Env:\TARVE_UPDATE_ARGUMENTS, Env:\TARVE_UPDATE_DIRECTORY -ErrorAction SilentlyContinue`,
			`$folder = [IO.Path]::GetDirectoryName($exe); $requests = $exe + '.update-launch-'`,
			`if (-not $directory -or -not (Test-Path -LiteralPath $directory)) { $directory = $folder }`,
			`# This launch, for the watchdog holding the lock to start once the trial is decided: handed while that one holds the lock and has not`,
			`# begun to close (its heartbeat is still there), else taken back unless it took it first; false when not handed. A name of its own:`,
			`# Windows reuses process ids.`,
			`function Request-Launch {`,
			`  $request = $requests + $PID + '-' + [Guid]::NewGuid().ToString('N')`,
			"  $text = [Text.Encoding]::UTF8.GetBytes($directory + \"`n\" + $arguments)",
			`  $stream = [IO.File]::Open($request + '.tmp', 'CreateNew', 'Write', 'None'); try { $stream.Write($text, 0, $text.Length) } finally { $stream.Dispose() }`,
			`  [IO.File]::Move($request + '.tmp', $request)`,
			`  $busy = $false; try { [IO.File]::Open($lock, 'OpenOrCreate', 'ReadWrite', 'ReadWrite').Dispose() } catch { $busy = $true }`,
			`  if ($busy -and (Test-Path -LiteralPath $alive)) { return $true }`,
			`  try { [IO.File]::Move($request, $request + '.tmp') } catch { return $true }`,
			`  [IO.File]::Delete($request + '.tmp'); return $false`,
			`}`,
			`# One watchdog per trial: this handle keeps every other one out until the trial is decided; another one hands its launch to this one.`,
			`$held = $null`,
			`while (-not $held) { try { $held = [IO.File]::Open($lock, 'OpenOrCreate', 'ReadWrite', 'None') } catch { if (Request-Launch) { exit 0 }; Start-Sleep -Milliseconds 100 } }`,
			`$type = [AppDomain]::CurrentDomain.DefineDynamicAssembly((New-Object Reflection.AssemblyName 'TarveUpdateWatchdog'), 'Run').DefineDynamicModule('TarveUpdateWatchdog').DefineType('TarveUpdateWatchdog', 'Public, Class')`,
			`function Import-Native([string]$name, [Type]$returns, [Type[]]$parameters) {`,
			`  $method = $type.DefinePInvokeMethod($name, 'kernel32.dll', 'Public, Static, PinvokeImpl', 'Standard', $returns, $parameters, 'Winapi', 'Unicode')`,
			`  $method.SetImplementationFlags('PreserveSig')`,
			`}`,
			`Import-Native 'MoveFileExW' ([bool]) @([string], [string], [int])`,
			`Import-Native 'CreateJobObjectW' ([IntPtr]) @([IntPtr], [IntPtr])`,
			`Import-Native 'AssignProcessToJobObject' ([bool]) @([IntPtr], [IntPtr])`,
			`Import-Native 'TerminateJobObject' ([bool]) @([IntPtr], [int])`,
			`Import-Native 'CreateProcessW' ([bool]) @([string], [Text.StringBuilder], [IntPtr], [IntPtr], [bool], [int], [IntPtr], [string], [IntPtr], [IntPtr])`,
			`Import-Native 'ResumeThread' ([int]) @([IntPtr])`,
			`Import-Native 'CloseHandle' ([bool]) @([IntPtr])`,
			`Import-Native 'TerminateProcess' ([bool]) @([IntPtr], [int])`,
			`$native = $type.CreateType()`,
			`function Touch { try { [IO.File]::WriteAllText($alive, '') } catch {} }`,
			// Not Get-FileHash: a script function of a module, which Windows PowerShell fails to load when the
			// PSModulePath it inherits names PowerShell 7's modules first (an app started from pwsh).
			`function Get-Sha256([string]$path) { $stream = [IO.File]::OpenRead($path); try { return [BitConverter]::ToString([Security.Cryptography.SHA256]::Create().ComputeHash($stream)).Replace('-', '').ToLowerInvariant() } finally { $stream.Dispose() } }`,
			`function Move-Atomically([string]$from, [string]$to) {`,
			`  for ($i = 0; $i -lt 100; $i++) { if ($native::MoveFileExW($from, $to, 9)) { return $true }; Start-Sleep -Milliseconds 100; if ($i % 10 -eq 0) { Touch } }`,
			`  return $false`,
			`}`,
			`function Start-Kept([string]$with = $arguments, [string]$in = $directory) {`,
			`  $info = New-Object Diagnostics.ProcessStartInfo $exe`,
			`  $info.Arguments = $with; $info.UseShellExecute = $false; $info.CreateNoWindow = $true; $info.WorkingDirectory = $in`,
			`  try { $null = [Diagnostics.Process]::Start($info) } catch {}`,
			`}`,
			`# Starts every launch handed here, one a watchdog cut short had taken too: taken by a rename, started, then deleted (should this`,
			`# watchdog be cut short between the two, the next one starts it again).`,
			`function Serve {`,
			`  foreach ($request in [IO.Directory]::GetFiles($folder, [IO.Path]::GetFileName($requests) + '*')) {`,
			`    if (-not $request.StartsWith($requests, [StringComparison]::OrdinalIgnoreCase) -or $request.EndsWith('.tmp')) { continue }`,
			`    $taken = $request; if (-not $request.EndsWith('.taken')) { $taken = $request + '.taken'; try { [IO.File]::Move($request, $taken) } catch { continue } }`,
			`    try { $text = [IO.File]::ReadAllText($taken) } catch { continue }`,
			"    $cut = $text.IndexOf(\"`n\")",
			`    if ($cut -ge 0) { $in = $text.Substring(0, $cut); if (-not $in -or -not (Test-Path -LiteralPath $in)) { $in = $folder }; Start-Kept $text.Substring($cut + 1) $in }`,
			`    Remove-Item -LiteralPath $taken -Force -ErrorAction SilentlyContinue`,
			`  }`,
			`}`,
			`# Ends every process of this user's that runs the failed build and started before the restore began (the app on trial, or one`,
			`# running it outside the job; no copy of the previous version can run from the executable's path once the swap succeeded): a start`,
			`# since then hands itself here and exits. One of another user's, or one it may not open, it neither sees nor ends.`,
			`function End-Instances { foreach ($process in Get-Process) { try { if ($process.Path -eq $exe -and $process.StartTime -lt $since) { $process.Kill(); $null = $process.WaitForExit(10000) } } catch {} } }`,
			`# The trial is decided. The heartbeat goes first, so that a start from now on runs by itself; then this launch (unless the app on trial`,
			`# was it) and every launch handed here start, the trial's files go and the record last; the lock goes with this process.`,
			`function Close([string[]]$also = @(), [switch]$started) {`,
			`  Remove-Item -LiteralPath $alive -Force -ErrorAction SilentlyContinue`,
			`  if (-not $started) { Start-Kept }`,
			`  Serve`,
			`  Remove-Item -LiteralPath (@($healthy, $watchdog) + $also) -Force -ErrorAction SilentlyContinue; Remove-Item -LiteralPath $trial -Force -ErrorAction SilentlyContinue`,
			`}`,
			`function Confirmed { try { return [IO.File]::ReadAllText($healthy).Trim() -eq [string]$app.Id } catch { return $false } }`,
			`Touch`,
			`for ($i = 0; $i -lt 300 -and (Get-Process -Id $parent -ErrorAction SilentlyContinue); $i++) { Start-Sleep -Milliseconds 100; if ($i % 10 -eq 0) { Touch } }`,
			`if (-not (Test-Path -LiteralPath $trial)) { Remove-Item -LiteralPath $alive -Force -ErrorAction SilentlyContinue; Start-Kept; Serve; exit 0 }`,
			`if ([IO.File]::ReadAllText($trial).Trim().ToLowerInvariant() -ne $sha) { Close @($fresh); exit 0 }`,
			`if (Test-Path -LiteralPath $fresh) {`,
			`  if (-not (Move-Atomically $fresh $exe)) {`,
			`    # Another copy of the previous version still runs it: the update is dropped, that version stays.`,
			`    Close @($fresh, $old); exit 1`,
			`  }`,
			`} elseif ((Get-Sha256 $exe) -ne $sha -or (Test-Path -LiteralPath $healthy)) {`,
			`  # Rolled back already, or confirmed while no watchdog ran: nothing is left to decide.`,
			`  Close; exit 0`,
			`}`,
			"$app = $null; $job = [IntPtr]::Zero",
			"$failedBefore = (Test-Path -LiteralPath $bad) -and ([IO.File]::ReadAllLines($bad) -contains $sha)",
			"if (-not $failedBefore) {",
			"  Remove-Item -LiteralPath $healthy -Force -ErrorAction SilentlyContinue",
			"  $job = $native::CreateJobObjectW([IntPtr]::Zero, [IntPtr]::Zero)",
			"  # Started suspended and put in the job before it runs: the job holds the app and every process it starts, and ending the job ends them all;",
			"  # what it starts inherits TARVE_UPDATE_WATCHED and so carries on in the job instead of handing itself to this watchdog.",
			"  $memory = [Runtime.InteropServices.Marshal]; $startup = $memory::AllocHGlobal(128); $created = $memory::AllocHGlobal(32); $process = [IntPtr]::Zero",
			"  try {",
			"    $memory::Copy((New-Object byte[] 128), 0, $startup, 128); $memory::WriteInt32($startup, 0, $(if ([IntPtr]::Size -eq 8) { 104 } else { 68 }))",
			`    $line = New-Object Text.StringBuilder ('"' + $exe + '"' + $(if ($arguments) { ' ' + $arguments } else { '' }))`,
			"    $env:TARVE_UPDATE_TRIAL = $healthy; $env:TARVE_UPDATE_WATCHED = $sha",
			`    try { $ok = $native::CreateProcessW($exe, $line, [IntPtr]::Zero, [IntPtr]::Zero, $false, 0x08000004, [IntPtr]::Zero, $directory, $startup, $created) } finally { Remove-Item Env:\TARVE_UPDATE_TRIAL, Env:\TARVE_UPDATE_WATCHED -ErrorAction SilentlyContinue }`,
			"    if ($ok) {",
			"      $process = $memory::ReadIntPtr($created, 0); $thread = $memory::ReadIntPtr($created, [IntPtr]::Size)",
			"      if ($job -eq [IntPtr]::Zero -or -not $native::AssignProcessToJobObject($job, $process)) { $job = [IntPtr]::Zero }",
			"      $app = [Diagnostics.Process]::GetProcessById($memory::ReadInt32($created, 2 * [IntPtr]::Size))",
			"      $null = $native::ResumeThread($thread); $null = $native::CloseHandle($thread)",
			"    }",
			"  } catch {",
			"    if ($process -ne [IntPtr]::Zero) { $null = $native::TerminateProcess($process, 1) }",
			"    $app = $null",
			"  } finally { $memory::FreeHGlobal($startup); $memory::FreeHGlobal($created) }",
			"  if ($app) {",
			"    $deadline = [DateTime]::UtcNow.AddMilliseconds($timeoutMs)",
			"    for ($i = 0; -not (Confirmed) -and -not $app.HasExited -and [DateTime]::UtcNow -lt $deadline; $i++) { Start-Sleep -Milliseconds 100; if ($i % 10 -eq 0) { Touch } }",
			"    if ((Confirmed) -or ($app.HasExited -and $app.ExitCode -eq 0)) { Close -started; exit 0 }",
			"  }",
			"}",
			"if ($app) {",
			"  if ($job -ne [IntPtr]::Zero) { $null = $native::TerminateJobObject($job, 1) } elseif (-not $app.HasExited) { try { $app.Kill() } catch {} }",
			"  $null = $app.WaitForExit(10000)",
			"}",
			"if (-not $failedBefore) {",
			"  # Recorded first: should the restore be cut short, the next start rolls back at once.",
			"  $stream = New-Object IO.FileStream($bad, [IO.FileMode]::Append, [IO.FileAccess]::Write, [IO.FileShare]::Read, 4096, [IO.FileOptions]::WriteThrough)",
			"  try { $line = [Text.Encoding]::ASCII.GetBytes($sha + \"`n\"); $stream.Write($line, 0, $line.Length); $stream.Flush($true) } finally { $stream.Dispose() }",
			"}",
			"# The previous build goes back however long it takes: while a process this watchdog cannot end or see, or a handle that does not",
			"# share deleting (a scanner's), keeps it out, the watchdog keeps the lock and its heartbeat and tries again; this launch and every",
			"# launch handed here start once it is back.",
			"if (Test-Path -LiteralPath $old) { $since = [DateTime]::Now; End-Instances; while (-not (Move-Atomically $old $exe)) { Touch; End-Instances } }",
			"Close",
			"",
		}, "\n")
	}
	s := shellString
	return strings.Join([]string{
		fmt.Sprintf("exe=%s sha=%s limit=%d", s(executable), s(sha256), (timeoutMs+99)/100),
		`old="$exe.old" fresh="$exe.update-new" trial="$exe.update-trial" alive="$exe.update-alive"`,
		`lock="$exe.update-lock" watchdog="$exe.update-watchdog" healthy="$exe.update-healthy" bad="$exe.update-bad"`,
		`folder=$(dirname -- "$exe") parent=$TARVE_UPDATE_PARENT directory=$TARVE_UPDATE_DIRECTORY requests="$exe.update-launch-"`,
		`unset TARVE_UPDATE_PARENT TARVE_UPDATE_SCRIPT TARVE_UPDATE_TRIAL TARVE_UPDATE_WATCHED TARVE_UPDATE_DIRECTORY`,
		`[ -n "$directory" ] && [ -d "$directory" ] || directory=$folder`,
		`quote() { rest=$1 q="'"; printf "'"; while :; do case $rest in *"$q"*) printf '%s' "${rest%%"$q"*}'\''"; rest=${rest#*"$q"};; *) printf '%s' "$rest"; break;; esac; done; printf "'"; }`,
		`# This launch, for the watchdog holding the lock to start once the trial is decided: handed while that one holds the lock and has not`,
		`# begun to close (its heartbeat is still there), else taken back unless it took it first; fails when not handed. A name of its own.`,
		`request_launch() {`,
		`  request="$requests$$-$(od -An -N8 -tx1 /dev/urandom | tr -d ' \n')"`,
		`  (set -C; { printf 'directory='; quote "$directory"; printf '\nset --'; for argument in "$@"; do printf ' '; quote "$argument"; done; printf '\n'; } > "$request.tmp") && mv -f -- "$request.tmp" "$request" || return 1`,
		`  if ! flock -n -s "$lock" true && [ -e "$alive" ]; then return 0; fi`,
		`  mv -- "$request" "$request.tmp" 2>/dev/null || return 0`,
		`  rm -f -- "$request.tmp"; return 1`,
		`}`,
		`# One watchdog per trial: the lock on descriptor 9 keeps every other one out until the trial is decided (what it starts does not`,
		`# inherit it); another one hands its launch to this one.`,
		`exec 9>>"$lock"`,
		`until flock -n 9; do request_launch "$@" && exit 0; sleep 0.1; done`,
		`flush() { sync -- "$@" 2>/dev/null || sync; }`,
		`touch_alive() { : > "$alive"; }`,
		`running() { kill -0 "$1" 2>/dev/null && [ "$(sed -n 's/^.*) \(.\).*/\1/p' "/proc/$1/stat" 2>/dev/null)" != Z ]; }`,
		`# The trial is decided. The heartbeat goes first (rm -f -- "$alive"), so that a start from now on runs by itself; then this launch`,
		`# (unless the app on trial was it) and every launch handed here start (serve), the trial's files go and the record last (finish);`,
		`# the lock goes with this process.`,
		`finish() { rm -f -- "$healthy" "$watchdog" "$@"; flush "$folder"; rm -f -- "$trial"; flush "$folder"; }`,
		`start_kept() { (cd -- "$directory" && exec "$exe" "$@" 9>&-) </dev/null >/dev/null 2>&1 & }`,
		`# Starts every launch handed here, one a watchdog cut short had taken too: taken by a rename, started, then deleted (should this`,
		`# watchdog be cut short between the two, the next one starts it again).`,
		`serve() {`,
		`  for request in "$requests"*; do`,
		`    case $request in *.tmp) continue;; *.taken) taken=$request;; *) taken="$request.taken"; mv -- "$request" "$taken" 2>/dev/null || continue;; esac`,
		`    (directory=; . "$taken"; [ -n "$directory" ] && [ -d "$directory" ] || directory=$folder; start_kept "$@")`,
		`    rm -f -- "$taken"`,
		`  done`,
		`}`,
		`# Ends every process of this user's still running the failed build (the app on trial, or one running it outside the scope; a copy of`,
		`# the previous version shows its executable as deleted once the swap replaced it). One of another user's it neither sees nor ends.`,
		`end_instances() { for process in /proc/[0-9]*; do [ "$(readlink "$process/exe" 2>/dev/null)" = "$exe" ] && kill -KILL "${process#/proc/}" 2>/dev/null; done; }`,
		`confirmed() { [ -n "$pid" ] && [ "$(cat -- "$healthy" 2>/dev/null)" = "$pid" ]; }`,
		`touch_alive`,
		`n=0; while [ -n "$parent" ] && running "$parent" && [ $n -lt 300 ]; do sleep 0.1; n=$((n+1)); [ $((n % 10)) -eq 0 ] && touch_alive; done`,
		`[ -f "$trial" ] || { rm -f -- "$alive"; start_kept "$@"; serve; exit 0; }`,
		`[ "$(tr -d ' \r\n' < "$trial")" = "$sha" ] || { rm -f -- "$alive"; start_kept "$@"; serve; finish "$fresh"; exit 0; }`,
		`if [ -e "$fresh" ]; then`,
		`  # Another copy of the previous version cannot hold it here (Linux replaces a running file): a failed rename drops the update.`,
		`  if ! mv -f -- "$fresh" "$exe"; then rm -f -- "$alive"; start_kept "$@"; serve; finish "$fresh" "$old"; exit 1; fi`,
		`  flush "$folder"`,
		`elif [ "$(sha256sum -- "$exe" | cut -d ' ' -f 1)" != "$sha" ] || [ -e "$healthy" ]; then`,
		`  # Rolled back already, or confirmed while no watchdog ran: nothing is left to decide.`,
		`  rm -f -- "$alive"; start_kept "$@"; serve; finish; exit 0`,
		`fi`,
		`pid= scope=`,
		`if ! grep -qx -- "$sha" "$bad" 2>/dev/null; then`,
		`  rm -f -- "$healthy"`,
		`  # A transient scope of the user's systemd holds the app and everything it starts, setsid or not; without one, setsid gives`,
		`  # it a session and process group of its own. Both exec in place: $! is the app. What it starts inherits TARVE_UPDATE_WATCHED`,
		`  # and so carries on beside it instead of handing itself to this watchdog.`,
		`  systemd-run --user --scope --quiet --collect true </dev/null >/dev/null 2>&1 9>&- && scope="tarve-update-$$"`,
		`  group=; command -v setsid >/dev/null 2>&1 && group=setsid`,
		`  (`,
		`    cd -- "$directory" 2>/dev/null; export TARVE_UPDATE_TRIAL="$healthy" TARVE_UPDATE_WATCHED="$sha"`,
		`    [ -z "$scope" ] || exec systemd-run --user --scope --quiet --collect --unit="$scope" -- $group "$exe" "$@" 9>&-`,
		`    exec $group "$exe" "$@" 9>&-`,
		`  ) </dev/null >/dev/null 2>&1 &`,
		`  pid=$!`,
		`  n=0; while ! confirmed && running "$pid" && [ $n -lt "$limit" ]; do sleep 0.1; n=$((n+1)); [ $((n % 10)) -eq 0 ] && touch_alive; done`,
		`  if confirmed; then rm -f -- "$alive"; serve; finish; exit 0; fi`,
		`  if ! running "$pid" && wait "$pid"; then rm -f -- "$alive"; serve; finish; exit 0; fi`,
		`fi`,
		`if [ -n "$pid" ]; then`,
		`  [ -z "$scope" ] || systemctl --user kill --signal=SIGKILL "$scope.scope" 2>/dev/null`,
		`  kill -KILL "-$pid" 2>/dev/null || kill -KILL "$pid" 2>/dev/null; wait "$pid" 2>/dev/null`,
		`fi`,
		"# Recorded first: should the restore be cut short, the next start rolls back at once.",
		`grep -qx -- "$sha" "$bad" 2>/dev/null || { printf '%s\n' "$sha" >> "$bad"; flush "$bad"; }`,
		"# A process running the failed build cannot keep the previous one out here; while renaming fails (permissions, a read-only or",
		"# failing disk), the watchdog keeps the lock and its heartbeat and tries again every second; this launch and every launch handed here",
		"# start once it is back.",
		`if [ -e "$old" ]; then end_instances; until mv -f -- "$old" "$exe"; do touch_alive; sleep 1; done; flush "$folder"; fi`,
		`rm -f -- "$alive"; start_kept "$@"; serve; finish`,
		"",
	}, "\n")
}

// ConfirmUpdate tells the rollback watchdog this version started fine, so it keeps it instead of
// restoring the previous one; true when this start was on trial. Only the process the watchdog
// started can confirm (the variable naming the marker leaves its environment at startup, so its
// children cannot); any other start returns false and leaves the trial alone. Call it once the
// app works; safe to call on every start.
func ConfirmUpdate() bool {
	updateTrialLock.Lock()
	marker := updateTrialMarker
	updateTrialMarker = ""
	updateTrialLock.Unlock()
	return marker != "" && replaceFileDurably(marker, []byte(strconv.Itoa(os.Getpid()))) == nil
}

// CleanupUpdate removes what a finished update left behind (`<exe>.old`); safe to call at any time:
// while an update is on trial or being installed its files stay, and on Windows and Linux they are
// removed under the same hold an install takes, so no install loses its `<exe>.old`.
func CleanupUpdate(executable string) {
	executable, err := executableOr(executable)
	if err != nil {
		return
	}
	files := updateFiles(executable)
	var leftovers []string
	for _, path := range []string{files.old, files.fresh, files.watchdog} {
		if info, err := os.Stat(path); err == nil && info.Mode().IsRegular() {
			leftovers = append(leftovers, path)
		}
	}
	if len(leftovers) == 0 || assertNoTrial(executable) != nil {
		return
	}
	if runtime.GOOS == "windows" || runtime.GOOS == "linux" {
		if holdUpdateFiles(executable, "cleanup\n") != nil {
			return
		}
		defer releaseUpdateFiles(executable)
	}
	for _, path := range leftovers {
		os.Remove(path)
	}
}
