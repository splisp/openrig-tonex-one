# Local patch over `midir` 0.10.4

Only the Windows (WinMM) input backend differs from crates.io `midir 0.10.4`:
- `src/backend/winmm/handler.rs`
- `src/backend/winmm/mod.rs`

(`Cargo.toml` also drops the example/test targets, whose files aren't vendored.)

## Reason
Upstream hands each filled sysex buffer back to WinMM (`midiInAddBuffer`) from inside the MIDI
input callback. WinMM allows only a short list of calls in a callback, and that isn't one of them.
When a USB MIDI device disappears while it is streaming sysex (the ToneX One rebooting into a RAM
firmware, or a pedal unplugged mid-dump), `midiInAddBuffer` notices the device change and closes
the vanished device from inside that device's own input thread. The close then waits forever for
that same thread, while holding WinMM's global lock. Every later MIDI call in the process
(`midiInGetNumDevs`, opening any port, `midiOutPrepareHeader`) hangs until the program is
restarted: OpenRig stopped seeing the pedal and all MIDI controllers. Seen on 2026-12-14 with
OpenRig for ToneX One v1.5.11 (thread stacks: `wdmaud!CMIDIInDevice::Close` called from
`winmmbase!midiInAddBuffer` inside `CMIDIInDevice::InputThreadProc`).

## Change
- Each input connection starts a `midir-winmm-requeue` thread. The callback only sends the
  buffer's address to it; the thread calls `midiInAddBuffer` under the handle's lock.
- Closing sets a `closing` flag under that lock before freeing the buffers, so the thread drops
  anything still queued; after `midiInClose` the channel is dropped and the thread joined.
- 64 sysex buffers instead of 4, so a burst of chunks still finds free buffers during the hop
  (16 still lost an occasional reply in a ToneX One backup, which keeps 16 ~600-byte replies in flight).
