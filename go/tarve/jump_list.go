package tarve

import (
	"errors"
	"fmt"
	"os"
	"runtime"
	"slices"
	"unicode/utf16"
)

// The app's jump list and the window's thumbnail toolbar (Windows), as @tarve/core's
// setJumpList, setThumbnailButtons and onThumbnailButton.

// JumpListTask is a jump list link: it starts the app again with Args (os.Args[1:] has them).
// Description is its tooltip; Icon an .ico, .exe or .dll path with the icon at IconIndex (the
// app's executable's icon without one). A Separator (tasks only) has nothing else.
type JumpListTask struct {
	Title       string
	Args        []string
	Description string
	Icon        string
	IconIndex   int
	Separator   bool
}

// JumpListCategory is a custom category of links, above the tasks; the user can remove its items.
type JumpListCategory struct {
	Title string
	Items []JumpListTask
}

// JumpList is the app's jump list: Tasks, custom Categories, and the shell's categories of the
// app's Recent and Frequent documents.
type JumpList struct {
	Tasks            []JumpListTask
	Categories       []JumpListCategory
	Recent, Frequent bool
}

// JumpListResult: Supported is false where there is no jump list (Linux, macOS, Android);
// Removed are the category items the user removed since the last list, left out of this one.
// CategoriesHidden: the user turned off "Show recently opened items" in Windows, which hides
// custom and known categories; they were left out and only the tasks show.
type JumpListResult struct {
	Supported        bool
	Removed          []JumpListTask
	CategoriesHidden bool
}

func (t JumpListTask) wire(where string) (S, error) {
	if t.Separator {
		return S{"separator": true}, nil
	}
	if t.Title == "" {
		return nil, fmt.Errorf("tarve: %s needs a title", where)
	}
	args := make([]any, len(t.Args))
	for i, arg := range t.Args {
		args[i] = arg
	}
	s := S{"title": t.Title, "args": args}
	if t.Description != "" {
		s["description"] = t.Description
	}
	if t.Icon != "" {
		s["icon"] = t.Icon
		s["iconIndex"] = t.IconIndex
	}
	return s, nil
}

func (l *JumpList) wire() (S, error) {
	tasks, categories, known := []any{}, []any{}, []any{}
	if l != nil {
		for i, task := range l.Tasks {
			item, err := task.wire(fmt.Sprintf("jump list task %d", i))
			if err != nil {
				return nil, err
			}
			tasks = append(tasks, item)
		}
		for i, category := range l.Categories {
			if category.Title == "" {
				return nil, fmt.Errorf("tarve: jump list category %d needs a title", i)
			}
			items := []any{}
			for j, task := range category.Items {
				if task.Separator {
					return nil, errors.New("tarve: jump list separators go between tasks only")
				}
				item, err := task.wire(fmt.Sprintf("jump list category %d item %d", i, j))
				if err != nil {
					return nil, err
				}
				items = append(items, item)
			}
			categories = append(categories, S{"title": category.Title, "items": items})
		}
		if l.Recent {
			known = append(known, "recent")
		}
		if l.Frequent {
			known = append(known, "frequent")
		}
	}
	launch := []any{}
	if exe, err := os.Executable(); err == nil {
		launch = append(launch, exe)
	}
	return S{"type": "jumpList", "launch": launch, "tasks": tasks, "categories": categories, "known": known}, nil
}

// SetJumpList replaces the app's jump list (Windows: the right-click menu of the taskbar button
// and Start entry); nil removes it. It stays after the app exits until replaced, and the Windows
// installer removes it on uninstall. On Linux declare tasks in package.json tarve.jumpList.tasks
// instead: tarve package writes them as the desktop entry's actions. It waits for native's
// answer: call it from a goroutine, not from a handler.
func (a *App) SetJumpList(list *JumpList) (JumpListResult, error) {
	command, err := list.wire()
	if err != nil {
		return JumpListResult{}, err
	}
	ev, err := a.Request(command, 0)
	if err != nil {
		return JumpListResult{}, err
	}
	if msg, _ := ev["error"].(string); msg != "" {
		return JumpListResult{}, errors.New(msg)
	}
	result := JumpListResult{}
	result.Supported, _ = ev["supported"].(bool)
	result.CategoriesHidden, _ = ev["categoriesHidden"].(bool)
	removed, _ := ev["removed"].([]any)
	for _, value := range removed {
		gone, _ := value.(map[string]any)
		task := JumpListTask{}
		task.Title, _ = gone["title"].(string)
		args, _ := gone["args"].([]any)
		for _, arg := range args {
			if text, ok := arg.(string); ok {
				task.Args = append(task.Args, text)
			}
		}
		if list != nil {
			task = list.find(task)
		}
		result.Removed = append(result.Removed, task)
	}
	return result, nil
}

// find is the category item of the list with gone's title and arguments, else gone.
func (l *JumpList) find(gone JumpListTask) JumpListTask {
	for _, category := range l.Categories {
		for _, item := range category.Items {
			if item.Title == gone.Title && slices.Equal(item.Args, gone.Args) {
				return item
			}
		}
	}
	return gone
}

// MaxThumbnailButtons is how many buttons a thumbnail toolbar has at most.
const MaxThumbnailButtons = 7

// ThumbnailButton is a button under the window's taskbar thumbnail. Icon is a PNG/JPEG/WebP/ICO
// path drawn at the small icon size; DismissOnClick closes the thumbnail on a click; NoBackground
// draws the icon without the button's frame. OnClick runs on a click.
type ThumbnailButton struct {
	ID, Tooltip, Icon                              string
	Disabled, Hidden, DismissOnClick, NoBackground bool
	OnClick                                        func()
}

// SetThumbnailButtons replaces the window's thumbnail toolbar buttons (Windows, at most 7; an
// empty list removes them) and reports whether the platform has one (nothing is sent elsewhere).
// A click runs the button's OnClick, then the OnThumbnailButton listeners.
func (a *App) SetThumbnailButtons(buttons []ThumbnailButton) (bool, error) {
	if len(buttons) > MaxThumbnailButtons {
		return false, fmt.Errorf("tarve: a thumbnail toolbar has at most %d buttons", MaxThumbnailButtons)
	}
	seen := map[string]bool{}
	for _, button := range buttons {
		if button.ID == "" || seen[button.ID] {
			return false, errors.New("tarve: thumbnail buttons need unique ids")
		}
		seen[button.ID] = true
		// UTF-16 units, as the native host and @tarve/core count them.
		if len(utf16.Encode([]rune(button.Tooltip))) > 259 {
			return false, errors.New("tarve: a thumbnail button tooltip is at most 259 characters")
		}
	}
	a.thumbnailHandlers = map[string]func(){}
	for _, button := range buttons {
		if button.OnClick != nil {
			a.thumbnailHandlers[button.ID] = button.OnClick
		}
	}
	if runtime.GOOS != "windows" {
		return false, nil
	}
	wire := make([]any, len(buttons))
	var handles []uint32
	defer func() {
		for _, handle := range handles {
			a.bridge.releaseBytes(handle)
		}
	}()
	for i, button := range buttons {
		s := S{"id": button.ID}
		if button.Tooltip != "" {
			s["tooltip"] = button.Tooltip
		}
		if button.Icon != "" {
			bytes, err := os.ReadFile(nativeAssetPath(button.Icon))
			if err != nil {
				return true, fmt.Errorf("tarve: thumbnail button icon: %w", err)
			}
			handle, err := a.bridge.putBytes(bytes)
			if err != nil {
				return true, err
			}
			handles = append(handles, handle)
			s["iconData"] = handle
		}
		for key, set := range map[string]bool{"disabled": button.Disabled, "hidden": button.Hidden, "dismissOnClick": button.DismissOnClick, "noBackground": button.NoBackground} {
			if set {
				s[key] = true
			}
		}
		wire[i] = s
	}
	a.sendPublic(S{"type": "thumbnailButtons", "buttons": wire})
	return true, nil
}

// OnThumbnailButton runs fn with the button's id on every thumbnail toolbar click, after the
// button's OnClick. It returns the function that removes fn.
func (a *App) OnThumbnailButton(fn func(id string)) func() {
	entry := &fn
	a.thumbnailListeners = append(a.thumbnailListeners, entry)
	return func() {
		for i, listener := range a.thumbnailListeners {
			if listener == entry {
				a.thumbnailListeners = append(a.thumbnailListeners[:i:i], a.thumbnailListeners[i+1:]...)
				return
			}
		}
	}
}

// thumbnailButtonEvent runs the handlers of a thumbnailButton click; true when one ran.
func (a *App) thumbnailButtonEvent(ev map[string]any) bool {
	id, _ := ev["id"].(string)
	ran := false
	if handler := a.thumbnailHandlers[id]; handler != nil && a.invoke("thumbnailButton", "", handler) {
		ran = true
	}
	for _, listener := range append([]*func(string){}, a.thumbnailListeners...) {
		l := *listener
		if a.invoke("thumbnailButton", "", func() { l(id) }) {
			ran = true
		}
	}
	return ran
}
