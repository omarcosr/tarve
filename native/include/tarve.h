#ifndef TARVE_H
#define TARVE_H
#include <stdint.h>
#ifdef __cplusplus
extern "C" {
#endif
/* All pointers refer to caller-owned buffers valid only for the duration of a call.
   Never unload the DLL until tarve_join has returned.
   Exactly one start per process (Winit's event loop lifecycle). */
uint32_t tarve_abi_version(void);
/* Optional: start GPU device creation before the document is ready. 0 auto, 1 gpu, 2 cpu. */
int32_t tarve_prewarm(uint32_t renderer);
/* The OS colour scheme, accent colour and contrast settings as UTF-8 JSON; from then on windows
   send `systemAppearance` events when the scheme or accent changes.
   Positive = bytes copied; < -1 = required capacity; -1 = error. */
int32_t tarve_system_appearance(uint8_t *buffer, uint32_t capacity);
/* The contrast settings, for the first view before the window opens: UTF-8 JSON
   {"highContrast":bool,"forcedColors"?:{...}} while more contrast is asked for or a palette is
   forced, 0 bytes while neither is. Call after tarve_prewarm. Same returns. */
int32_t tarve_contrast(uint8_t *buffer, uint32_t capacity);
/* Whether the app is in front of the user, for the first view before the window opens:
   0 active, 1 inactive, 2 background (Android's activity; always 0 elsewhere). Once the app
   started, `lifecycle` events bring each change. */
int32_t tarve_lifecycle(void);
/* UTF-8 JSON document/command, explicit byte length, no NUL terminator. 0 = success. */
int32_t tarve_start(const uint8_t *json, uint32_t length);
int32_t tarve_send(const uint8_t *json, uint32_t length);
/* UTF-8 Windows named-pipe path used only as an event-loop wake signal.
   Positive = bytes copied; < -1 = required capacity; -1 = error. */
int32_t tarve_event_pipe_name(uint8_t *buffer, uint32_t capacity);
/* Legacy blocking wait. Positive = bytes copied; < -1 = required capacity (event retained).
   -1 = error. The JS bridge uses the named pipe above plus tarve_poll_events below. */
int32_t tarve_wait_event(uint8_t *buffer, uint32_t capacity);
/* Non-blocking dequeue. Positive = bytes copied; < -1 = required capacity; 0 = empty. */
int32_t tarve_poll_event(uint8_t *buffer, uint32_t capacity);
/* Non-blocking dequeue of every queued event that fits, in order: each as its length (u32 LE),
   a u32 LE that is 1 on the last when the batch emptied the queue, the event, then zeros to a
   multiple of 8. Positive = bytes written; < -1 = what the first event needs; 0 = empty. */
int32_t tarve_poll_events(uint8_t *buffer, uint32_t capacity);
int32_t tarve_last_error(uint8_t *buffer, uint32_t capacity);
/* Call after receiving closed. Joins the native window thread and drops every byte handle. */
int32_t tarve_join(void);
#ifdef __APPLE__
/* macOS: AppKit runs only on the process main thread, so the window runs there while the app
   runs on threads of its own. On the main thread, before the app starts, tarve_main_claim makes
   it the window's thread; flags: 1 = SIGINT and SIGTERM reach the app's thread, for a host whose
   runtime hears signals only on the main thread: one byte each (the signal's number) on the Unix
   socket whose path tarve_main_signals copies out (its length; negative: the capacity it needs),
   for as long as that thread stays connected; before it connects and after it ends they end the
   process as usual, as tarve_main_signal_default does for a signal the app has no listener for.
   Then tarve_main_loop runs the window tarve_start hands it (tarve_start
   called on the main thread itself builds the window there and returns; any other thread waits
   until its event loop exists) until tarve_main_quit, whose code (0-255) it returns; a window
   still open then quits. tarve_main_attach, on the app's own thread, ends the loop when that
   thread ends, however it ends, with 1 unless tarve_main_quit gave a code before. tarve_start on
   the main thread before tarve_main_claim, or on another thread with no loop claimed, fails.
   0 / the code = success, -1 = error. */
int32_t tarve_main_claim(uint32_t flags);
int32_t tarve_main_loop(void);
int32_t tarve_main_quit(int32_t code);
int32_t tarve_main_attach(void);
int32_t tarve_main_signals(uint8_t *buffer, uint32_t capacity);
int32_t tarve_main_signal_default(int32_t signal);
#endif
/* Byte handles: payloads as raw bytes instead of base64 (an image's "data", an app font, the
   window icon, the tray's "iconData", secureStore "data"). tarve_bytes_put copies up to 128 MiB and returns a handle a
   document or command names where it would put base64 (0 = error); tarve_bytes_release drops it
   (1, or 0 when none is held). A document with "byteHandles": true gets the bytes of events as
   {"handle","length"}: tarve_bytes_take copies them out and releases the handle. Positive =
   bytes copied; < -1 = required capacity (handle kept); -1 = error. */
uint32_t tarve_bytes_put(const uint8_t *bytes, uint32_t length);
int32_t tarve_bytes_take(uint32_t handle, uint8_t *buffer, uint32_t capacity);
int32_t tarve_bytes_release(uint32_t handle);
/* Blocking error dialog with one OK button, for an app that ended with an error and has no
   console (UTF-8 title and message, explicit lengths). Needs no running app.
   0 = dismissed; 1 = no dialog on this platform or none could be shown; -1 = error. */
int32_t tarve_fatal_dialog(const uint8_t *title, uint32_t title_length, const uint8_t *message, uint32_t message_length);
#ifdef __cplusplus
}
#endif
#endif
