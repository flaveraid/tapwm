# Roadmap

No dates. See also [Known issues](known-issues.md).

## Planned

| Area | Feature |
|---|---|
| On-screen keyboard | Next-word suggestions, English first |
| Bar | Progress from KDE apps |
| Bar | Progress from dfiles |
| Bar | Drag an app onto the screen to pair it with the current window |
| Performance | [Cheaper background blur](#background-blur) |
| Settings app | Blur strength slider |
| Settings app | Switch costly effects off on battery, off by default |
| Architecture | [Decouple components so they run on their own](decoupling.md) |

## Considering

| Area | Feature |
|---|---|
| On-screen keyboard | Swipe typing |
| Security | Password prompt for administrator tasks (polkit) |
| Platform | Phones running Linux: whether to support them |

## Background blur

Measured with [tap-profile](profiling.md) on a Surface Pro 7+, with video behind the control panel. Battery use in
watts was not measured.

| Measure | Blur off | Blur on |
|---|---|---|
| Frames per second | 24.6 | 25.5 |
| Frames late | 17% | 43% |
| tapwm, processor | 3.5% | 13.2% |
| tapwm, graphics chip | 2.7% | 6.7% |
| Graphics chip asleep | 90% | 80% |

One blur takes 3.2 ms on the processor and 1.1 ms on the graphics chip. Likely cause, not confirmed: the setup of
about 10 drawing steps per frame.
