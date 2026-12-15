pub(super) const MANUAL: &[(&str, &str)] = &[
    (
        "capture",
        concat!(
            "Run a Rhai script and receive its print lines followed by its non-unit return value. Use print(value) for intermediate output. ",
            "Variables and successfully defined functions are available to later calls in the same running chat. ",
            "windows() returns top-level application windows with id, title, bounds {x,y,width,height} in physical pixels, foreground and minimized. ",
            "activate(id) requests foreground for an available, visible and unminimized window and returns whether it is actually foreground. ",
            "capture_desktop() captures the virtual desktop as an overview and returns width, height, area, monitors and the native action number. ",
            "capture_window(id) or capture_window(\"Lumi\") with a unique exact title (ASCII case-insensitive) captures the visible screen region including occlusion without activating it. It also returns window_id and complete window_bounds. ",
            "capture_region(x,y,width,height) captures a physical screen rectangle clipped to available displays. Images are scaled to a longest edge of 1920 at most. ",
            "screen_at(x, y) converts zero-based pixel indices in the last delivered screenshot to physical screen coordinates. ",
            "window_at(id, x, y) converts the same pixel into the specified window's full bounds. A stale screenshot requires a new capture. ",
        ),
    ),
    (
        "doodle",
        concat!(
            "To point something out on the user's actual desktop use temporary click-through doodles. Locate it first using current controls or screenshot coordinates. Do not click when only explaining. ",
            "Call doodle(#{rect:[x,y,w,h]}) or use ONE of circle:[cx,cy,r], arrow:[x1,y1,x2,y2], highlight:[x,y,w,h], line:[[x,y],...], text:#{at:[x,y],value:\"Here\"}, spotlight:[x,y,w,h], ripple:[x,y]. Labels up to 48 characters, lines 2-256 points. ",
            "Optional second map e.g. doodle(#{circle:[x,y,32]}, #{window:id,color:\"rose\",ms:8000}). Coordinates are physical screen pixels unless window is set (then window-local and follows moves). Colors rose/mint/violet/gold/blue. Lifetime 1000-60000 ms, default 8000. ",
            "When speak is available, add part:1 (1-based) to the options to cue a mark with that part of the next speak in this turn. Finish scheduling BEFORE calling speak. Without part draw immediately. ",
            "Marks can appear in screenshots. Use doodle_clear() to remove this session's marks and cues before the next step, then recheck the UI. The user can clear all with Ctrl+Shift+F9. ",
        ),
    ),
    (
        "input",
        concat!(
            "mouse_position() and mouse_move(x, y) use physical screen pixels. mouse_move(id, x, y) uses the window's full local bounds. ",
            "mouse_down(button), mouse_up(button), click(button) and double_click(button) accept left, middle or right. Down/up return whether an input was sent. ",
            "scroll(horizontal, vertical) takes Windows wheel deltas (120 per notch), positive right and up. Held inputs are released before the call ends. ",
            "drag(button, x1, y1, x2, y2) moves between two screen points while holding one button. drag(id, button, x1, y1, x2, y2) uses window-local points. ",
            "drag_path(button, points, interval_ms) holds a button through all [[x,y], ...] screen points in order. An initial id argument uses window-local points. ",
            "key_down(key), key_up(key), key_press(key), key_combo([key, ...]) and type_text(text) target the actual foreground application. ",
            "Use key names such as Ctrl, Shift, Alt, Left, Enter, A, 0 and F1. Use type_text for Unicode. Combinations press in order and release in reverse. ",
        ),
    ),
    (
        "uia",
        concat!(
            "uia_desktop_root() and uia_window_root(id) return data.ref. uia_tree(ref) reads the control view. ",
            "uia_tree(ref, #{view: \"raw\" | \"control\" | \"content\", depth: 2, limit: 24, cursor: previous_next}) returns data.nodes and data.next. UIA results have ok, data or error. See computer_help(\"controls\") for batch search, focus, navigation, toggle, range and views, and computer_help(\"visual\") for verified mouse targeting. ",
            "uia_find(scope_ref, #{name, automation_id, control_type, class_name, view}) uses exact filters (optional name_contains adds case-insensitive substring matching) and returns the unique node with data.ref. control_type accepts a canonical name such as Edit, a localized name, or a numeric type ID. uia_properties(ref) reads current properties and supported patterns. ",
            "uia_list(ref, #{action: \"invoke\" | \"expand\" | \"collapse\" | \"expand_state\" | \"scroll\" | \"scroll_percent\" | \"scroll_state\" | \"scroll_into_view\" | \"find_item\" | \"realize\" | \"select\" | \"add_to_selection\" | \"remove_from_selection\" | \"is_selected\" | \"selection\"}) uses the matching UIA Pattern. scroll takes horizontal and vertical amounts: none, small_increment, small_decrement, large_increment, large_decrement. find_item takes name and returns data.ref and data.virtualized. selection returns data.items. add_to_selection and remove_from_selection change one item. scroll_percent takes horizontal and/or vertical from 0 to 100, omitted axes stay unchanged. Read current state after an action is accepted. ",
            "uia_value(ref, #{action: \"get\"}) returns data.value and data.read_only. With #{action: \"set\", value: text} it sets the entire writable Value. ",
            "uia_text(ref, #{action: \"document\" | \"find\" | \"read\" | \"move\" | \"expand\" | \"select\" | \"selection\"}) uses Text ranges. document and find return data.ref and data.text; find takes text and optional backward and ignore_case. read and select take range from the same control. selection returns data.ranges containing selected text. move takes range, unit (character, word, line, paragraph, page or document), signed count and optional endpoint (start or end). expand takes range and unit. Both return a new data.ref and data.text, leaving the original range unchanged. Text reads accept max_chars (default 4096, -1 for all). To edit via keyboard, explicitly confirm the foreground and focus before sending keys. ",
            "uia_table(ref, #{action: \"size\" | \"cell\" | \"row_headers\" | \"column_headers\"}) queries Grid or Table. size returns data.rows and data.columns; cell takes zero-based row and column and returns data.cell with its ref, properties, and patterns. Header queries return data.headers, an empty array when no headers are exposed by a supported Table Pattern. ",
            "uia_window(ref, #{action: \"state\" | \"set_state\" | \"transform_state\" | \"move\" | \"resize\" | \"close\"}) uses Window or Transform. set_state takes state: normal, maximized, or minimized. move takes x and y (physical screen coordinates). resize takes positive width and height in physical pixels. Read state or re-enumerate windows after an accepted action. ",
        ),
    ),
    (
        "events",
        concat!(
            "uia_subscribe(scope_ref, #{kind: \"structure\" | \"property\" | \"focus\" | \"selection\"}) returns data.id for continued notifications within this session. property takes a properties array of UIA property IDs or name, automation_id, class_name, control_type, enabled, offscreen, focused, bounds, value, selected, expand_state, toggle, or range. uia_events(id) drains data.events and reports data.dropped since the last read. Event sender and affected runtime IDs identify notifications; use live UIA queries to confirm current state. uia_unsubscribe(id) ends observation. ",
            "uia_wait(scope_ref, #{condition: \"appears\", query: find_filters}) waits for a unique match and returns data.node. For disappears pass target with the previously observed control ref. For property pass target and state: #{property: name, value: expected}; use name, value, enabled, offscreen, focused, selected, expanded (bool), toggle (on/off/indeterminate), range (number), range_changed (different from number) or actionable (bool). Optional positive timeout_ms and attempts cap live checks including the first, within the script deadline. Only conditions are retried. Inspect error.code for uia_wait_timeout or uia_attempts_exhausted. ",
            "uia_snapshot(scope_ref, #{view, depth, limit}) prefetches control attributes and returns source snapshot with data.id, data.generation, data.nodes, data.next and data.refresh. uia_snapshot_page(id, #{limit, cursor: previous_next}) refreshes any reported changes before paging. Omit the cursor for the first page or after uia_snapshot_stale. Pass rebuild: true for a fresh traversal without a cursor. uia_diff(before_id,after_id) compares two stored snapshots of the same root/view/depth by runtime ID, returning added and changed refs from the second and removed refs from the first. Use live queries for current control state before an action. ",
        ),
    ),
    (
        "controls",
        concat!(
            "UIA results use ok with data or error. Pattern calls have automatic focus disabled. Apps can still change focus. Only request focus or activate a window when required. uia_focused() and uia_at(x,y) return the current focused node and the node at physical screen pixels respectively. uia_navigate(ref,direction) takes parent, first, last, next or previous in Control view. ",
            "uia_find_all(root, #{query: #{name_contains: \"Save\", control_type: \"Button\"}, summary:true, limit:12}) returns data.nodes and next_offset. An empty map uses defaults. query uses uia_find filters, depth defaults to unlimited, pass offset for more results. summary returns only visible enabled controls with focus or action capabilities. uia_batch([ref1,ref2]) returns the full node array in data. Full nodes include focusable, password, help_text, access_key, accelerator_key and physical bounds {left,top,right,bottom}. ",
            "uia_control(ref, #{action:\"focus\"}) requests focus. Other actions: toggle_state reads data.state (off/on/indeterminate), toggle cycles once, range reads value, minimum, maximum, small_change, large_change, read_only, set_range takes numeric value. views returns current and views with id/name, set_view takes id. legacy reads LegacyIAccessible role, state, name, description, shortcut, default_action. legacy_default invokes the default action, legacy_set takes a text value. Check patterns before use and verify actual changes after accepted actions. ",
        ),
    ),
    (
        "visual",
        concat!(
            "wait_ms(ms) pauses within the call deadline. hover(x,y,ms) uses physical screen pixels. uia_clickable(ref) returns data.x,y for a verified hit. control_hover(ref,ms) moves and waits. control_click(ref,button,count) uses left/right/middle and 1 or 2, rechecking the target. For pointing only do not click. ",
            "capture_control(ref) captures current physical bounds including occlusion. capture_zoom(x,y,w,h,factor) enlarges a region by an integer >=2, up to 1920 pixels per edge. pixel_color(x,y) reads live screen r,g,b. image_at(x,y) maps screen to last delivered screenshot pixels. control_at(ref,x,y) maps screenshot to local physical offsets and control_pixel(ref,x,y) maps back. Use fresh captures after layout changes. ",
            "wait_visual(x,y,w,h,#{condition:\"stable\",timeout_ms:1500}) compares RGB samples within this call. changed waits for a difference from the initial sample. stable requires unchanged samples for stable_ms (default 300). interval_ms defaults to 100. Allow time for at least two samples before timeout. Durations positive. Returns false on local timeout. Samples never replace the delivered screenshot. ",
        ),
    ),
    (
        "limits",
        concat!(
            "Only the last successful capture of this call is attached, including on script error or timeout, if this model accepts images. ",
            "Catch desktop errors with try/catch to read code and message. The script has 30 seconds from desktop acquisition and 16 KiB of text output. ",
            "If the desktop is busy the script does not run and a new call is needed."
        ),
    ),
];
