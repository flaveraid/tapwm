# Development

## Code

| File | What it does |
|---|---|
| `src/gesture.rs` | Recognizes gestures and decides which touches the app gets |
| `src/config.rs` | The settings file |
| `src/colors.rs` | The colors, and the file that matugen writes |
| `src/layers.rs` | Launchers, panels and other parts of a shell |
| `src/strip.rs` | Window positions, scrolling and animation |
| `src/floating.rs` | Which windows float, and where they go |
| `src/pip.rs` | Picture-in-picture windows, and the corners that they stay in |
| `src/pip_shell.rs` | The protocol for those, which Smithay does not have |
| `src/foreign.rs` | Lets dialogs belong to windows of other programs |
| `src/overview.rs` | The row of all windows, and how it slides |
| `src/labels.rs` | Has the icons, names and buttons in the overview painted, in a thread of its own |
| `src/overview_buttons.rs` | Where the buttons in the overview are, and what they do |
| `src/problems.rs` | Shows mistakes in the settings on the screen |
| `src/bar.rs` | Moves and shrinks windows for the bar of tap-shell, and shows previews on it |
| `src/wallpaper.rs` | Has swaybg show the wallpaper |
| `src/drift.rs` | Moves the wallpaper a little along with the windows |
| `src/memory.rs` | Keeps the use of memory low |
| `src/animation.rs` | Settings for animations, and their curves |
| `src/panels.rs` | Lets launchers, panels and the on-screen keyboard come and go gently |
| `src/closing.rs` | Pictures of closed windows and panels, so that they can slide or fade away |
| `src/blur.rs` | Blurs what is behind see-through panels and windows, and the wallpaper in the overview |
| `src/blur_shell.rs` | Lets programs ask for that |
| `src/keyboards.rs` | Keyboard detaching and the on-screen keyboard |
| `src/text_input.rs` | Notices when an app has a text field, for the on-screen keyboard |
| `src/virtual_keyboard.rs` | Typing from on-screen keyboards |
| `src/input_method.rs` | Gives input methods what is typed on them |
| `src/typing_help.rs` | Tells the on-screen keyboard what is in the text field, so that it can suggest words |
| `src/sandbox.rs` | Keeps sandboxed apps from features that are not meant for them |
| `src/limits.rs` | The list of programs that may do more than ordinary apps |
| `src/activation.rs` | Lets programs bring windows to the front, unless the person has gone elsewhere since |
| `src/lock.rs` | Locking the screen |
| `src/lock_keys.rs` | Lets tap-lock say when it needs the on-screen keyboard |
| `src/lock_surface.rs` | Lets shells take down their lock screen without being cut off |
| `src/sleep.rs` | Locks before the tablet sleeps and when its cover closes |
| `src/power_button.rs` | Does what the settings say when the power button is pressed |
| `src/monitors.rs` | The screens: swapping between them, plugging in, mirroring, and moving windows |
| `src/rotation.rs` | Turns the screen along with the tablet |
| `src/watcher.rs` | Ends the login if tapwm dies while locked |
| `src/session.rs` | Tells D-Bus and systemd that a desktop is running |
| `src/x11.rs` | Starts the program that lets X11 apps run |
| `src/idle.rs` | Tells other programs when the tablet is not in use, and locks, turns off the screen and sleeps then |
| `src/touches.rs` | The dots that show where fingers are |
| `src/toplevels.rs` | The window list for panels |
| `src/workspaces.rs` | Workspace indicators for panels |
| `src/screen.rs` | Turning the screen off, and night light |
| `src/output_settings.rs` | Display settings |
| `src/capture.rs` | Screenshots and screen recording |
| `tapboard/` | The on-screen keyboard, a program of its own |
| `tap-shell/` | The gesture bar, a program of its own |
| `tap-progress/` | Runs programs in a terminal and tells tap-shell how far they are, a program of its own. `terminal.rs` passes everything on between the program and the real terminal, `scan.rs` finds the reports in that, and `report.rs` sends them |
| `tap-lock/` | The lock screen of tap-shell, a program of its own |
| `tap-settings/` | The settings app, a program of its own |
| `tapdraw/` | Finds apps, and paints their names and icons, for tapwm and tap-shell. Paints text and icons for the settings app. Paints what is on the keys of tapboard, too. Changes single settings in their files. Reads the file of a font once and shares it between names, until the program rests |
| `src/state.rs` | Compositor state and the main loop's bookkeeping |
| `src/handlers.rs` | Wayland protocols |
| `src/input.rs` | Touch, pointer and keyboard routing |
| `src/shortcuts.rs` | Shortcuts that the bar and gestures send, and which keys the app in use gets |
| `src/shortcut_label.rs` | The label at the fingers that says which shortcut a gesture sent |
| `src/render.rs` | What to draw |
| `src/backend/` | Real screen, desktop window, and in-memory for tests |

### The bar

The bar of [tap-shell](tap-shell.md) and tapwm share the work through a protocol of their own. The bar
draws itself, follows the fingers on it and says where the strip should be. tapwm moves the strip and
shrinks windows, so that they never wait for another program, and draws the previews in holes that the
bar leaves for them. If the bar crashes, tapwm puts all windows back.

Home belongs to tap-shell as well, but tapwm moves it along with the windows. It is there from the last
window on, so that it does not have to be painted during the swipe that leads to it. Lists are cut into
bands, each with a surface of its own. tapwm shows these in another place when a list scrolls, and
tap-shell only paints the ones that come next.

A picture is first described as a list of shapes, lines, text and icons. That list is compared with
the one of the last picture, and only the rows where they differ are painted and sent to tapwm. So
nothing has to say what has changed.

| File in `tap-shell/src/` | What it does |
|---|---|
| `map.rs` | Where each piece of the bar goes |
| `pills.rs` | The shortcuts at the left of the bar |
| `touch.rs` | What fingers do |
| `motion.rs` | Springs |
| `draw/` | Says how the bar, menus, Home and the panel look, and `canvas.rs` paints what is new of that |
| `glass.rs` | Tells tapwm which parts of a surface are see-through and need the blur |
| `tray/` | Finds the tray icons of apps and their menus, on a thread of its own. `old.rs` does that for X11 apps, on another one that only runs along with the X server, and `pins.rs` remembers which are on the bar |
| `sheet.rs` | What is in the menu of a window, and what fingers do there |
| `popup.rs` | Shows that menu |
| `panel/` | The panel: `plan.rs` has what is on it and what fingers do there, `pages.rs` the same for its pages, `choices.rs` for choosing monitors, audio outputs and SIM cards, airplane mode and the power menu, `mod.rs` moves it |
| `memory.rs` | Gives memory back after use |
| `card.rs` | Surfaces that show over the rest for a while, such as menus and the panel |
| `bands.rs` | Lists that scroll without being painted anew |
| `clock.rs` | The time and the battery |
| `notices/` | Takes the notifications of apps, on a thread of its own, and keeps them |
| `bubble.rs` | Shows a new notification |
| `progress.rs` | Takes what apps say about their progress, on a thread of its own, and finds the windows that it is about |
| `home/` | Home: `mod.rs` has what fingers do there, `places.rs` where everything goes, `pins.rs` what is pinned, `fan.rs` the fan, `category.rs` what kind of app something is |
| `finder.rs` | The list of apps and windows: what is in it, and what fingers and keys do there |
| `page.rs` | Shows Home, and the search there or over the windows |
| `keys.rs` | What the keys of a keyboard mean |
| `launch.rs` | Starts apps, and remembers which |
| `bus.rs` | What the tray and notifications have in common for D-Bus |
| `system.rs`, `system/` | Brightness, volume, monitors and turning the computer off, on threads that only run along with the panel |
| `radios/` | Wi-Fi networks, Bluetooth devices and mobile data, on another such thread |
| `airplane.rs` | Remembers what airplane mode turned off |
| `profiles.rs` | Reads and changes the power profile, also for the settings app |
| `show_keys.rs` | Remembers when the on-screen keyboard came up by itself, while the panel has that turned off |
| `view.rs` | Puts these together for one screen |
| `wayland/` | The connection to tapwm, and everything that is not about one screen only |

### Blur

A program names the parts of its surface that need a blur. What is below them is drawn a second time, at half the
size, then halved in steps and enlarged again. The graphics chip mixes neighbouring pixels at each step, so there is
no shader and no unsafe code. The result is kept until something below it changes.

The overview blurs the whole wallpaper in the same way, also where it is larger than the screen. So the result can
move along with a wallpaper that moves.

### The settings app

| File in `tap-settings/src/` | What it does |
|---|---|
| `pages.rs` | What is on each page. A new setting goes here, with a literal name and a short note, as described there. So do other words to find it by, and what it needs: a program (`needs`) or another setting (`unless`) |
| `files.rs` | Changes the settings files and leaves the rest of them alone |
| `gestures.rs` | The gestures and what they can do |
| `regions.rs` | Regions, and what a finger that drags one does to it |
| `shortcuts.rs` | Shortcuts and their keys, and the pad to choose keys on |
| `pictures.rs` | Finds pictures, and makes small ones on a thread of its own |
| `theme.rs` | Has matugen make the colors |
| `search.rs` | Finds pages and settings by what is typed |
| `view.rs` | Where things are, and what fingers and keys do there |
| `draw.rs` | Paints it |
| `wayland.rs` | The window |

A test fills the settings files with everything that the app can write, and checks that tapwm, tap-shell
and tapboard accept it.

### The lock screen

tap-lock paints with the code of tap-shell, but shares nothing else with it, so that neither can take
the other down.

| File in `tap-lock/src/` | What it does |
|---|---|
| `gate.rs` | What fingers and keys do |
| `view.rs` | Where things go on one screen |
| `wayland.rs` | The connection to the compositor |
| `secret.rs` | Keeps what was typed |
| `checker.rs` | Has passwords checked by another process |
| `pam.rs` | What that process does: asks PAM |

### Several screens

Most of the code deals with one screen at a time. What belongs to that one is directly in `App`,
and the others wait in `App::parked`. `App::on(monitor, ...)` swaps the two to do something on
another screen. Between events, it is always the turn of the screen in use.

Places are measured from the corner of each screen. Only the mouse pointer has one place for all
of them, measured from the corner of the tablet's screen.

## Tests

`cargo test` runs the whole compositor in memory with real Wayland clients and
simulated fingers and monitors. It needs no screen, but `dbus-daemon` for pretend apps
and services, and `Xvfb` for an app with an old tray icon.

## Measuring on a tablet

`python3 tools/measure.py` measures the graphics memory, GPU, CPU and battery use of tapwm
while it runs. Run it in a terminal on the tablet, unplugged. It takes about four minutes and
tells you what to do. The battery figure is for the whole tablet, screen included, so it only
says something about tapwm next to a run in another desktop with the same brightness and
windows. After logging in, wait some minutes first, as desktops often look for updates then.
The script only sees your own programs, not those of the system. It has been used on one
tablet, a Surface Pro 7+.

## Unsafe code

Unsafe code is denied by default. There are seven exceptions, each marked with the reason
it is sound. Three are calls that Smithay and calloop require, one copies
screenshots into memory shared with the program that asked for them, and one has the C library
give memory back to the system early. The last two are in `tap-lock/src/pam.rs`, because PAM is a C
library. They only run in the process that checks passwords.

## Protocols

| For | Protocol |
|---|---|
| Panels, launchers, wallpaper, on-screen keyboards | wlr-layer-shell |
| Blur behind see-through panels and windows | ext-background-effect v1 |
| Typing from on-screen keyboards | virtual-keyboard |
| Input methods and their suggestions | input-method v2, text-input v3 |
| Listing windows | wlr-foreign-toplevel-management, which can also switch and close them, and ext-foreign-toplevel-list |
| Workspace indicators | ext-workspace |
| Bringing a window to the front | xdg-activation |
| Dialogs | xdg-dialog, and xdg-foreign v1 and v2 for those of other programs |
| Picture-in-picture | xx-pip v1, which is experimental. Its description is in `protocols/`, taken from KWin |
| The bar of tap-shell | tapwm-bar v1, which is in `protocols/`. Only for tapwm and tap-shell, as it can change with each version |
| Lock screen | ext-session-lock |
| When tap-lock needs the on-screen keyboard | tapwm-lock v1, which is in `protocols/`. Only for tapwm and tap-lock |
| Noticing that the tablet is idle | ext-idle-notify, idle-inhibit |
| Turning the screen off | wlr-output-power-management |
| Night light | wlr-gamma-control |
| Display settings | wlr-output-management |
| Screenshots and recording | wlr-screencopy, ext-image-copy-capture |
| Clipboard history | wlr-data-control, ext-data-control |
| Recognizing sandboxed apps | security-context |
