package tarve

import (
	"bytes"
	"errors"
	"runtime"
	"sync"
	"unsafe"

	"github.com/ebitengine/purego"
)

// FileLock is an exclusive lock on a file held by this process (LockFile), as @tarve/core's
// lockFile: native/src/file_lock.rs, through the native library.
type FileLock struct {
	path string
	mu   sync.Mutex
	id   int32
	held bool
}

// fileLockNative holds the native library's lock entry points, opened on first use apart from any
// app, as file-lock.ts opens its own. Each writes its error into the buffer passed (UTF-8, then a
// 0 byte) when it returns -1, so goroutines failing at once each read their own.
var fileLockNative struct {
	once         sync.Once
	err          error
	lock, unlock uintptr
}

func fileLockLibrary() error {
	fileLockNative.once.Do(func() {
		path, err := LibraryPath()
		if err != nil {
			fileLockNative.err = err
			return
		}
		handle, err := dlopen(path)
		if err != nil {
			fileLockNative.err = err
			return
		}
		for _, s := range []struct {
			name string
			addr *uintptr
		}{{"tarve_file_lock", &fileLockNative.lock}, {"tarve_file_unlock", &fileLockNative.unlock}} {
			if *s.addr, err = dlsym(handle, s.name); err != nil {
				fileLockNative.err = err
				return
			}
		}
	})
	return fileLockNative.err
}

// fileLockError is the error an entry point that returned r wrote into buf, if r is below 0.
func fileLockError(r uintptr, buf []byte) error {
	if int32(uint32(r)) >= 0 {
		return nil
	}
	if n := bytes.IndexByte(buf, 0); n > 0 {
		return errors.New(string(buf[:n]))
	}
	return errors.New("tarve: native file lock call failed")
}

// LockFile takes an exclusive lock on the file at path (made when missing) for this process, or
// returns nil while another holder has it: another process, or another lock of this one. The OS
// lets it go when the process ends, however it ends (a crash, a kill), so a lock that is free
// tells that its last holder is gone. Windows opens the file without sharing (no other program
// opens it meanwhile); elsewhere it is flock, which only other lockers respect. The error, when
// the file cannot be opened, starts with Node's code ("ENOENT: …" for a missing folder).
func LockFile(path string) (*FileLock, error) {
	if err := fileLockLibrary(); err != nil {
		return nil, err
	}
	name := []byte(path)
	var p uintptr
	if len(name) > 0 {
		p = uintptr(unsafe.Pointer(unsafe.SliceData(name)))
	}
	buf := make([]byte, 1024)
	r, _, _ := purego.SyscallN(fileLockNative.lock, p, uintptr(len(name)), uintptr(unsafe.Pointer(&buf[0])), uintptr(len(buf)))
	runtime.KeepAlive(name)
	if err := fileLockError(r, buf); err != nil {
		return nil, err
	}
	if id := int32(uint32(r)); id > 0 {
		return &FileLock{path: path, id: id, held: true}, nil
	}
	return nil, nil
}

// Path is the file locked, as given.
func (l *FileLock) Path() string { return l.path }

// Release lets the lock go; the file stays. Again, or after Remove, it does nothing.
func (l *FileLock) Release() error { return l.unlock(false) }

// Remove deletes the file while still holding it, so no other locker takes it in between, then
// lets the lock go.
func (l *FileLock) Remove() error { return l.unlock(true) }

func (l *FileLock) unlock(remove bool) error {
	l.mu.Lock()
	defer l.mu.Unlock()
	if !l.held {
		return nil
	}
	l.held = false
	flag := uintptr(0)
	if remove {
		flag = 1
	}
	buf := make([]byte, 1024)
	r, _, _ := purego.SyscallN(fileLockNative.unlock, uintptr(uint32(l.id)), flag, uintptr(unsafe.Pointer(&buf[0])), uintptr(len(buf)))
	return fileLockError(r, buf)
}
