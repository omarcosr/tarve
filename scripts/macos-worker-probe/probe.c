// A stand-in for the native loop: the process main thread blocks in a CFRunLoop while a JS
// Worker calls into this same library. CI-only (.github/workflows/macos-worker-probe.yml).
#include <CoreFoundation/CoreFoundation.h>
#include <dispatch/dispatch.h>
#include <pthread.h>
#include <signal.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/un.h>
#include <unistd.h>

enum { RUNNING, QUIT, SIGTERM_STOP, SIGINT_STOP, WORKER_ENDED };

static atomic_int stop_reason;
static atomic_int main_jobs;
static atomic_int exit_code = -1;
static atomic_int attached_threads;
static pthread_key_t worker_key;
static pthread_once_t key_once = PTHREAD_ONCE_INIT;
static int listener = -1;
static char socket_path[104];

static void stop_on_main(void *reason) {
  int expected = RUNNING;
  atomic_compare_exchange_strong(&stop_reason, &expected, (int)(intptr_t)reason);
  CFRunLoopStop(CFRunLoopGetMain());
}

static void stop_with(int reason) {
  dispatch_async_f(dispatch_get_main_queue(), (void *)(intptr_t)reason, stop_on_main);
}

static void worker_thread_ended(void *value) {
  (void)value;
  fprintf(stderr, "probe: attached thread ended (pthread key destructor)\n");
  stop_with(WORKER_ENDED);
}

static void make_key(void) { pthread_key_create(&worker_key, worker_thread_ended); }

int probe_is_main_thread(void) { return pthread_main_np(); }

int probe_attach(void) {
  pthread_once(&key_once, make_key);
  pthread_setspecific(worker_key, (void *)1);
  return atomic_fetch_add(&attached_threads, 1) + 1;
}

void probe_set_exit_code(int code) { atomic_store(&exit_code, code); }
int probe_exit_code(void) { return atomic_load(&exit_code); }

static void count_job(void *unused) {
  (void)unused;
  if (pthread_main_np()) atomic_fetch_add(&main_jobs, 1);
}

void probe_post_main(void) { dispatch_async_f(dispatch_get_main_queue(), NULL, count_job); }
int probe_main_jobs(void) { return atomic_load(&main_jobs); }

int probe_listen(void) {
  snprintf(socket_path, sizeof socket_path, "/tmp/tarve-probe-%d.sock", getpid());
  unlink(socket_path);
  listener = socket(AF_UNIX, SOCK_STREAM, 0);
  struct sockaddr_un address = {0};
  address.sun_family = AF_UNIX;
  strncpy(address.sun_path, socket_path, sizeof address.sun_path - 1);
  if (bind(listener, (struct sockaddr *)&address, sizeof address) != 0) return -1;
  return listen(listener, 1);
}

int probe_socket_path(char *out, int capacity) {
  int length = (int)strlen(socket_path);
  if (length > capacity) return -length;
  memcpy(out, socket_path, length);
  return length;
}

static void wake_from_main(void *unused) {
  (void)unused;
  int stream = accept(listener, NULL, NULL);
  if (stream < 0) return;
  char byte = 'x';
  write(stream, &byte, 1);
  close(stream);
}

void probe_wake_socket(void) { dispatch_async_f(dispatch_get_main_queue(), NULL, wake_from_main); }

void probe_quit(void) { stop_with(QUIT); }

static void on_signal(void *reason) { stop_on_main(reason); }

static void no_op(CFRunLoopTimerRef timer, void *info) {
  (void)timer;
  (void)info;
}

/** Blocks the main thread until probe_quit, SIGTERM, SIGINT or the attached thread's end. */
int probe_main_loop(void) {
  if (!pthread_main_np()) return -1;
  struct sigaction ignore = {0}, old_term, old_int;
  ignore.sa_handler = SIG_IGN;
  sigaction(SIGTERM, &ignore, &old_term);
  sigaction(SIGINT, &ignore, &old_int);
  dispatch_source_t term = dispatch_source_create(DISPATCH_SOURCE_TYPE_SIGNAL, SIGTERM, 0, dispatch_get_main_queue());
  dispatch_source_t interrupt = dispatch_source_create(DISPATCH_SOURCE_TYPE_SIGNAL, SIGINT, 0, dispatch_get_main_queue());
  dispatch_set_context(term, (void *)(intptr_t)SIGTERM_STOP);
  dispatch_set_context(interrupt, (void *)(intptr_t)SIGINT_STOP);
  dispatch_source_set_event_handler_f(term, on_signal);
  dispatch_source_set_event_handler_f(interrupt, on_signal);
  dispatch_resume(term);
  dispatch_resume(interrupt);
  CFRunLoopTimerRef keep = CFRunLoopTimerCreate(NULL, CFAbsoluteTimeGetCurrent() + 1e9, 1e9, 0, 0, no_op, NULL);
  CFRunLoopAddTimer(CFRunLoopGetMain(), keep, kCFRunLoopCommonModes);
  while (atomic_load(&stop_reason) == RUNNING) CFRunLoopRun();
  CFRunLoopRemoveTimer(CFRunLoopGetMain(), keep, kCFRunLoopCommonModes);
  CFRelease(keep);
  dispatch_source_cancel(term);
  dispatch_source_cancel(interrupt);
  sigaction(SIGTERM, &old_term, NULL);
  sigaction(SIGINT, &old_int, NULL);
  if (listener >= 0) {
    close(listener);
    unlink(socket_path);
  }
  return atomic_load(&stop_reason);
}
