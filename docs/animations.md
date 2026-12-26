# Animations

Each of these can be turned off, or given another duration and curve:

| Table | What moves | Styles |
| --- | --- | --- |
| `slide` | Windows, after a swipe and when one opens or closes | |
| `split` | Two windows that begin to share the screen, or stop | |
| `window-open`, `window-close` | The window itself, on top of the sliding | yes |
| `overview` | All windows, when the overview opens and closes | |
| `panel-open`, `panel-close` | Launchers, panels and notifications | yes |
| `on-screen-keyboard` | The on-screen keyboard, in from its edge and out again | |
| `rotation` | The old picture, which fades into the new one | |

The styles are `fade`, `zoom`, `slide` and `none`. The curves are `linear`, `ease-out`,
`ease-in-out` and `spring`. What you leave out keeps its default:

```toml
[animations]
enabled = true       # false turns all of them off
speed = 1.0          # 2.0 is twice as fast

[animations.window-open]
style = "zoom"
duration = 200       # milliseconds
curve = "ease-out"
```

## Good to know

While your fingers are on the screen, windows follow them, whatever the settings say. The lock
screen always appears at once. Screenshots leave out panels that are just fading away.

## With a desktop shell

Noctalia and Dux animate their launchers as well. Both run at the same time, so it does not take
longer. To leave it to the shell, set `enabled = false` for `panel-open` and `panel-close`.
