#!/usr/bin/env python3
"""Measures the graphics memory, GPU, CPU and battery use of the running compositor.

Run it in a terminal inside tapwm, on battery and without sudo. It takes about four
minutes and tells you what to do. It only reads from /proc and /sys, sends nothing
anywhere, and writes its report to ~/tapwm-measure.txt. The report names the programs
that use the most, but no window titles, files or command lines.

In another desktop it measures that one's compositor with a still screen, to compare.
"""

import os
import platform
import shutil
import subprocess
import sys
import time
from pathlib import Path

PROC = Path("/proc")
SYS = Path("/sys")
REPORT = Path.home() / "tapwm-measure.txt"
# Process names are cut off after 15 characters.
COMPOSITORS = [
    "tapwm", "kwin_wayland", "gnome-shell", "niri", "sway", "Hyprland",
    "cosmic-comp", "labwc", "wayfire", "river",
]
GET_READY = 10
SAMPLE_EVERY = 5
MIB = 1024 * 1024
UNITS = {"": 1, "KiB": 1024, "MiB": MIB}


def read(path):
    try:
        return Path(path).read_text(errors="replace").strip()
    except OSError:
        return None


def number(path):
    text = read(path)
    try:
        return int(text)
    except (TypeError, ValueError):
        return None


def my_processes():
    """The ID and name of each process of this user."""
    found = {}
    for entry in PROC.iterdir():
        if not entry.name.isdigit():
            continue
        try:
            if entry.stat().st_uid == os.getuid():
                found[int(entry.name)] = read(entry / "comm") or "?"
        except OSError:
            pass
    return found


def gpu_clients(pid):
    """What the kernel says about each connection of a process to the GPU.

    Returns None if it may not be read. Descriptors can be duplicates of the same
    connection, so they are told apart by the ID that the kernel gives.
    """
    clients = {}
    try:
        descriptors = list((PROC / str(pid) / "fdinfo").iterdir())
    except PermissionError:
        return None
    except OSError:
        return {}
    for descriptor in descriptors:
        text = read(descriptor)
        if not text or "drm-client-id" not in text:
            continue
        fields = {}
        for line in text.splitlines():
            key, _, value = line.partition(":")
            fields[key] = value.strip()
        client = {"total": 0, "shared": 0, "resident": 0, "ns": 0, "memory": False}
        for key, value in fields.items():
            amount, _, unit = value.partition(" ")
            if not key.startswith("drm-") or not amount.isdigit():
                continue
            kind = key.split("-")[1]
            if kind in ("total", "shared", "resident") and unit in UNITS and "cycles" not in key:
                client[kind] += int(amount) * UNITS[unit]
                client["memory"] = True
            elif kind == "engine" and unit == "ns":
                client["ns"] += int(amount)
        clients[fields.get("drm-pdev"), fields["drm-client-id"]] = client
    return clients


def usage(pid):
    """CPU time, wakeups and GPU time of a process so far."""
    cpu = wakeups = 0
    try:
        for thread in (PROC / str(pid) / "task").iterdir():
            schedstat = read(thread / "schedstat")
            if schedstat:
                cpu += int(schedstat.split()[0])
            for line in (read(thread / "status") or "").splitlines():
                if line.startswith("voluntary_ctxt_switches"):
                    wakeups += int(line.split()[1])
    except OSError:
        pass
    clients = gpu_clients(pid)
    return cpu, wakeups, {key: client["ns"] for key, client in (clients or {}).items()}


def main_memory(pid):
    """The process's share of main memory in bytes."""
    for line in (read(PROC / str(pid) / "smaps_rollup") or "").splitlines():
        if line.startswith("Pss:"):
            return int(line.split()[1]) * 1024
    return None


def batteries():
    supplies = SYS / "class/power_supply"
    if not supplies.is_dir():
        return []
    # A pen or mouse has a battery too, with the scope "Device".
    return [
        supply for supply in sorted(supplies.iterdir())
        if read(supply / "type") == "Battery" and read(supply / "scope") != "Device"
    ]


def battery_watts():
    """The power that flows out of the battery now, or None if it is not known."""
    total = None
    for battery in batteries():
        if read(battery / "status") != "Discharging":
            continue
        micro = number(battery / "power_now")
        if micro is None:
            current, voltage = number(battery / "current_now"), number(battery / "voltage_now")
            if current is None or voltage is None:
                continue
            micro = current * voltage / 1e6
        if micro:
            total = (total or 0) + abs(micro) / 1e6
    return total


def gpu_asleep_ms():
    for path in sorted((SYS / "class/drm").glob("card*/gt/gt0/rc6_residency_ms")):
        return number(path)
    return None


def screen_is_on():
    """Whether a screen is on, or None if the kernel does not say."""
    states = [read(path) for path in (SYS / "class/drm").glob("card*-*/dpms")]
    return "On" in states if states else None


def mib(amount):
    return "unknown" if amount is None else f"{amount / MIB:.1f} MiB"


def measure(seconds, compositor):
    """Prints nothing while it measures, as that would redraw the screen."""
    names = my_processes()
    before = {pid: usage(pid) for pid in names}
    asleep = gpu_asleep_ms()
    start = time.monotonic()
    watts, memory = [], []
    while True:
        left = start + seconds - time.monotonic()
        if left <= 0:
            break
        time.sleep(min(SAMPLE_EVERY, left))
        power = battery_watts()
        if power is not None:
            watts.append(power)
        memory.append(gpu_memory(compositor))
    elapsed = time.monotonic() - start
    asleep_after = gpu_asleep_ms()
    screen_on = screen_is_on()

    rows = []
    for pid, name in names.items():
        cpu, wakeups, gpu = usage(pid)
        cpu_before, wakeups_before, gpu_before = before[pid]
        rows.append({
            "pid": pid,
            "name": name,
            "cpu": max(0, cpu - cpu_before) / elapsed / 1e7,
            "wakeups": max(0, wakeups - wakeups_before) / elapsed,
            "gpu": sum(max(0, ns - gpu_before.get(key, 0)) for key, ns in gpu.items())
            / elapsed / 1e7,
        })
    return {
        "seconds": elapsed,
        "watts": watts,
        "screen_on": screen_on,
        "asleep": None if None in (asleep, asleep_after)
        else (asleep_after - asleep) / elapsed / 10,
        "memory": [sample for sample in memory if sample],
        "main_memory": [main_memory(pid) for pid in compositor],
        "rows": rows,
        "all_memory": {pid: gpu_memory([pid]) for pid in names},
    }


def gpu_memory(pids):
    """Total, shared and resident bytes, or None if the kernel does not say."""
    clients = {}
    for pid in pids:
        clients.update(gpu_clients(pid) or {})
    clients = [client for client in clients.values() if client["memory"]]
    if not clients:
        return None
    return tuple(sum(client[kind] for client in clients)
                 for kind in ("total", "shared", "resident"))


def describe(title, result, compositor):
    lines = [f"== {title} ({result['seconds']:.0f} s) =="]
    if result["screen_on"] is False:
        lines.append("note: the screen had turned off by the end")
    watts = result["watts"]
    if watts:
        lines.append(
            f"battery, whole tablet: {sum(watts) / len(watts):.2f} W on average "
            f"(from {min(watts):.2f} to {max(watts):.2f}, {len(watts)} readings)"
        )
    else:
        lines.append("battery: not measured (plugged in, or the battery does not say)")
    if result["asleep"] is not None:
        lines.append(f"graphics chip asleep: {result['asleep']:.1f}% of the time")

    own = [row for row in result["rows"] if row["pid"] in compositor]
    lines.append(
        f"compositor: CPU {sum(row['cpu'] for row in own):.2f}% of one core, "
        f"{sum(row['wakeups'] for row in own):.1f} wakeups/s, "
        f"GPU {sum(row['gpu'] for row in own):.2f}%"
    )
    known = [size for size in result["main_memory"] if size is not None]
    lines.append(f"compositor main memory: {mib(sum(known) if known else None)}")
    if result["memory"]:
        total, shared, resident = max(result["memory"])
        lines.append(
            f"compositor graphics memory at most: {mib(total)} "
            f"({mib(shared)} of it shared with programs or the screen, {mib(resident)} in use)"
        )
    else:
        lines.append("compositor graphics memory: the kernel does not say")

    lines.append("busiest programs (CPU, wakeups/s, GPU, graphics memory):")
    rows = sorted(result["rows"], key=lambda row: row["cpu"] + row["gpu"], reverse=True)
    for row in rows[:8]:
        memory = result["all_memory"][row["pid"]]
        lines.append(
            f"  {row['name']:<16} {row['cpu']:6.2f}% {row['wakeups']:7.1f} {row['gpu']:6.2f}%  "
            f"{mib(memory[0]) if memory else '-'}"
        )
    return "\n".join(lines)


def system(name, compositor):
    lines = [
        "tapwm measurement 1",
        f"compositor: {name}, {len(compositor)} process(es)",
        f"kernel: {platform.release()}",
        f"model: {read(SYS / 'class/dmi/id/product_name')}",
    ]
    for connector in sorted((SYS / "class/drm").glob("card*-*")):
        if read(connector / "status") == "connected":
            mode = (read(connector / "modes") or "?").splitlines()[0]
            lines.append(f"screen: {connector.name} {mode}, {read(connector / 'enabled')}")
    for light in sorted((SYS / "class/backlight").glob("*")):
        now, most = number(light / "brightness"), number(light / "max_brightness")
        if now is not None and most:
            lines.append(f"brightness: {now * 100 / most:.0f}%")
    for battery in batteries():
        lines.append(
            f"battery: {read(battery / 'status')}, {read(battery / 'capacity')}%"
        )
    if any(gpu_clients(pid) is None for pid in compositor):
        lines.append("note: the kernel does not let this user look at the compositor's GPU use")
    return "\n".join(lines)


def say_done():
    if not shutil.which("notify-send"):
        return
    try:
        subprocess.run(
            ["notify-send", "Measured", "You can go back to the terminal."],
            check=False, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=5,
        )
    except (OSError, subprocess.TimeoutExpired):
        pass


def main():
    if len(sys.argv) > 1:
        print(__doc__.strip())
        return 0 if sys.argv[1] in ("-h", "--help") else 2
    names = my_processes()
    name = next((name for name in COMPOSITORS if name in names.values()), None)
    if name is None:
        print("No compositor that this script knows is running.")
        return 1
    compositor = [pid for pid, comm in names.items() if comm == name]

    steps = [(
        "Still screen", 120,
        "Leave this terminal on the screen and do not touch anything for 2 minutes.",
    )]
    if name == "tapwm":
        steps += [
            ("Swiping", 40,
             "Swipe left and right between your windows without a break for 50 seconds."),
            ("Overview", 30,
             "Swipe in from the left edge to show all windows, and leave it like that "
             "for 40 seconds."),
        ]

    print(f"Measuring {name}. Please unplug the charger, and keep the screen brightness as it is.")
    if name == "tapwm":
        print("Have three or four windows open, this terminal included.")
    report = [system(name, compositor)]
    for title, seconds, instruction in steps:
        print(f"\n{title}: {instruction}")
        input(f"Press Enter, and then you have {GET_READY} seconds before it starts. ")
        time.sleep(GET_READY)
        result = measure(seconds, compositor)
        say_done()
        report.append(describe(title, result, compositor))
        print("Done.")
    text = "\n\n".join(report) + "\n"
    REPORT.write_text(text)
    print(f"\n{text}\nThis is also in {REPORT}.")
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (KeyboardInterrupt, EOFError):
        print("\nStopped.")
        sys.exit(130)
