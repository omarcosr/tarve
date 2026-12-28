# Runs a command (its arguments) inside a job object of its own and, when it ends, prints the peak
# committed memory of the job's largest process (rustc, link) and of the whole job:
#   MEMJOB peak-process-mb=<n> peak-job-mb=<n>
# Exits with the command's exit code.
import ctypes
import ctypes.wintypes as w
import subprocess
import sys

kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)


class Io(ctypes.Structure):
    _fields_ = [(name, ctypes.c_ulonglong) for name in ("reads", "writes", "others", "read_bytes", "write_bytes", "other_bytes")]


class Basic(ctypes.Structure):
    _fields_ = [
        ("per_process_user_time", ctypes.c_longlong), ("per_job_user_time", ctypes.c_longlong), ("flags", w.DWORD),
        ("min_working_set", ctypes.c_size_t), ("max_working_set", ctypes.c_size_t), ("active_processes", w.DWORD),
        ("affinity", ctypes.c_size_t), ("priority_class", w.DWORD), ("scheduling_class", w.DWORD),
    ]


class Extended(ctypes.Structure):
    _fields_ = [
        ("basic", Basic), ("io", Io), ("process_memory_limit", ctypes.c_size_t), ("job_memory_limit", ctypes.c_size_t),
        ("peak_process", ctypes.c_size_t), ("peak_job", ctypes.c_size_t),
    ]


kernel32.CreateJobObjectW.restype = w.HANDLE
kernel32.GetCurrentProcess.restype = w.HANDLE
kernel32.AssignProcessToJobObject.argtypes = [w.HANDLE, w.HANDLE]
kernel32.QueryInformationJobObject.argtypes = [w.HANDLE, ctypes.c_int, ctypes.c_void_p, w.DWORD, ctypes.c_void_p]

job = kernel32.CreateJobObjectW(None, None)
if not job or not kernel32.AssignProcessToJobObject(job, kernel32.GetCurrentProcess()):
    sys.exit(f"memjob: no job object (error {ctypes.get_last_error()})")
code = subprocess.call(sys.argv[1:])
info = Extended()
if not kernel32.QueryInformationJobObject(job, 9, ctypes.byref(info), ctypes.sizeof(info), None):
    sys.exit(f"memjob: cannot read the job's memory (error {ctypes.get_last_error()})")
print(f"MEMJOB peak-process-mb={info.peak_process // 2**20} peak-job-mb={info.peak_job // 2**20}", flush=True)
sys.exit(code)
