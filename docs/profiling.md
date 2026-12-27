# Profiling

`tap-profile` records where time goes in tapwm, tap-shell, tapboard, tap-lock, tap-settings and tap-progress.

```sh
tap-profile
```

Use the tablet normally for the next 13 seconds, then return to the terminal. The report is also kept in
`~/.local/state/tap-profile/last/`.

| Command | Purpose |
|---|---|
| `tap-profile NAME` | Keep the recording under this name |
| `tap-profile -s 30 -d 5` | Record for 30 seconds, after 5 seconds |
| `tap-profile --compare A B` | Compare two recordings |

After an update, log out and in once. Programs from before the update do not take part.

## Report

| Section | Contents |
|---|---|
| Frames | Frames shown, and how many missed the next refresh of the screen |
| Graphics chip | Speed and sleep (Intel only) |
| Programs | Processor, graphics, wakeups and memory of all your programs, such as Firefox |
| Graphics chip, by step | What tapwm has the graphics chip do, such as `blur surface` |
| Processor, by step | What each program does. `own share` leaves out the steps inside it |
| Longest | The slowest moments, with the step that took the longest |

- `pass`: everything a program does before it sleeps again.
- A share is a part of the time of one processor core, or of the graphics chip.
- At 60 Hz, there are 16.7 ms for each frame.

**Timeline:** open `trace.json` of a recording in [Perfetto](https://ui.perfetto.dev).

## Example: blur

1. Open the control panel over a window that moves, such as a video.
2. Run `tap-profile blur-on`.
3. Turn off **Background blur** in the settings app.
4. Do the same again, with `tap-profile blur-off`.
5. Run `tap-profile --compare blur-on blur-off`.

| Step | Blur |
|---|---|
| `blur surface` | Behind the bar, the control panel and windows |
| `blur overview` | The wallpaper in the overview |

## Battery

`python3 tools/measure.py` in the source measures battery use with a still screen, while swiping and in the
overview. Run it on battery, some minutes after logging in. It takes about four minutes. Compare only runs at the
same brightness and with the same windows.

## Privacy

Recordings stay on the tablet. They have names of programs and times, but no window titles, files or typed text.
