# Quire on Coffee and on NativeGPUI, measured

Quire is a notes app for the Mac. It exists twice: the released app on NativeGPUI, and a port to Coffee 0.1.2. Both have the same look and share the same Rust core for files, Markdown and databases. These are ten measurements of the two side by side.

**In short:** Coffee opens faster, uses less memory, and needs far less CPU to scroll. At rest they are level. NativeGPUI is ahead in one place, which is typing in a short page. The largest gaps, on very long pages, say more about the two editors than about the frameworks.

## Results

Medians. Lower is better, except for frames per second.

| # | What | NativeGPUI | Coffee |
|---|---|---|---|
| 1 | Launch until the page is on screen, a handful of notes | 487 ms | **413 ms** |
| 2 | The same with 2,000 notes | 560 ms | **466 ms** |
| 3 | CPU time spent on that launch, 2,000 notes | 347 ms | **317 ms** |
| 4 | Memory at rest, a handful of notes / 2,000 notes | 62 / 81 MB | 59 / 77 MB |
| 5 | Memory after opening 12 pages, some of them very long | 265 MB | **103 MB** |
| 6 | At rest with 2,000 notes: CPU, and wake-ups a second | 0.6 %, 2.7 | 0.8 %, 3.1 |
| 7 | Typing in a short page: key to screen, and CPU per key | **32 ms, 12 ms** | 43 ms, 19 ms |
| 8 | Scrolling a page of 20 sections: frames a second, and CPU | 59, 39 % | 59, **17 %** |
| 9 | Opening a page of 20 sections / of 300 sections | 86 / 503 ms | 85 / **108 ms** |
| 10 | Size of the program, stripped | 20.7 MB | **8.3 MB** |

Percentages are of one core. Memory is what Activity Monitor shows (the physical footprint).

### More on some of them

| What | NativeGPUI | Coffee |
|---|---|---|
| Typing in a page of 20 sections: key to screen, CPU per key | 25 ms, 25 ms | 45 ms, 21 ms |
| Typing in a page of 300 sections | 73 ms, 135 ms | **40 ms, 25 ms** |
| Scrolling a page of 300 sections | 14 fps, 101 % | **59 fps, 19 %** |
| Scrolling a database of 1,000 rows | 59 fps, 92 % | 59 fps, **16 %** |
| WindowServer while scrolling the page of 20 sections | **19 %** | 29 % |
| Packages in `Cargo.lock` | 620 | 86 |

## What belongs to the framework, and what to the app

- **Long pages (9, and 300 sections above).** The NativeGPUI editor draws every block of a page. The one on Coffee was written later and only draws what is near the window. NativeGPUI could do that too, so these gaps are not the framework's.
- **The database.** Coffee's `list` builds only the rows in view, which comes for free, and has all 1,000. The older app draws its first 100 rows at once and has a “Show More” button.
- **Typing.** On a short page both draw everything, so this is the fairest comparison of the two editors, and Coffee's is about 11 ms later. I can't say that this is Coffee's doing. A window with nothing but Coffee's own `editor` also had a median of 32 ms, the same as AppKit's text view. My tool missed about a third of the frames in that small test, so take it as a hint that the delay is in Quire's own editor.
- **WindowServer.** While scrolling it works harder for the Coffee app. Both together, app and WindowServer, still come to 46 % against 58 %.

## Something found on the way

The Coffee app first woke up 15 times a second at rest and used 1.5 % CPU. That was Quire's fault. A timer looked at the notes folder every two seconds through `entity.update`, and every view that reads the entity was drawn again, though nothing had changed. Row 6 is from after the fix, an entity of its own that no view reads.

`update_if` is made for this and is in the reference. But `cx.every` and `cx.spawn` run as updates of their entity as well, and there is nothing at those two that says they draw its readers again. A sentence there would have saved me the search.

## How it was measured

- **Machine:** a virtual Mac with 4 cores of an M4 Max and 8 GB, macOS 27.3.1, a 60 Hz screen. Its graphics are virtual too, so treat the times as a comparison and not as what a real Mac would give.
- **Builds:** both from the same commit, with `--release` and thin LTO. The NativeGPUI app is at revision `63a384c`, with GPUI from Zed.
- **Same conditions:** the same generated folder of about 2,000 notes, a copy for each. The same page, the same window size, light appearance. The two took turns.
- **Left out of the older app:** Spotlight and the Sparkle updater, as the port has neither yet. For this both ran without their app bundles. In their bundles, with everything in them and a handful of notes, the window was there after 386 ms (NativeGPUI) and 263 ms (Coffee).
- **Key to screen, launching, opening:** from sending the event or starting the program until ScreenCaptureKit got a frame with the change, by the time it was displayed. For launches and pages that is the first frame that looks like the finished page. It includes the system's animation for a new window.
- **CPU, memory, wake-ups:** from `proc_pid_rusage`. For WindowServer from `ps`, which is coarse.
- **Scrolling:** 120 scroll events a second for 5 seconds down and 4 up. The table shows the way down.
- **Runs:** 6 for launches (4 for their CPU time), 12 for opening each page, 3 of 120 keys for typing, 3 for everything else.

## What this doesn't tell

- All launches are warm. None was the first after a restart.
- There was no measurement on a real screen, at 120 Hz, or of energy.
- The Coffee app doesn't have everything that the older one has. Split view, Apple Calendar, selecting several rows and some smaller things are missing, and a part of the smaller size comes from that.
- Coffee dropped slightly more frames when scrolling the page of 20 sections: 3 of about 300 were late in the middle run against 1, and 16 in its worst run.
