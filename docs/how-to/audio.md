# Mix the audio

Every input tile has its own audio controls:

- **Fader**: from -96 dB (silent) to +12 dB. 0 dB leaves the sound unchanged.
- **M** mutes the input.
- **S** solos it. While any input is soloed, only soloed inputs are heard, in
  recordings and streams too. Turn it off again before going on.
- **Meter**: green is normal, yellow is above -12 dB and red is above -3 dB.
  Lower the fader if it reaches red.

The **Master** meter in the bottom bar shows the final mix. That mix is what
gets recorded and streamed, unless you pick another bus.

## Make a second mix

A bus is a separate mix of the same inputs, like a second pot on the stove: a
recording without music, or the voices alone in a presenter's headphones. There
is the **Master** bus and seven more, **A** to **G**.

1. Click **Audio buses** in the top bar.
2. In the list of inputs, turn on the buses each one should be heard on. New
   inputs are on **Master** only. Turn **Master** off to keep an input out of the main mix.
3. Set the fader of the bus, or **M** to mute it. The other buses do not change.
4. Next to the fader, choose the sound device that plays the bus. Without one it is
   mixed but not played.
5. At the bottom, choose the buses for the **Recording**, **Stream** and **Replay**.
   A change applies the next time each one starts.

An input's own fader, mute, solo, delay and voice settings apply on every bus.

### Use a sound card with many channels

A sound card with eight outputs is like a row of eight sockets. Each bus can have a
socket of its own: **Master** on 1 and 2 for the room, **A** on 3 and 4 for the
presenter's headphones.

- **To play a bus**: beside its device, pick **Channels 3 + 4**. A single channel, such
  as **Channel 5**, plays both sides mixed together. Several buses can share a device.
- **To add a microphone**: open **Add input**, **Audio device** and the card, then pick
  its channel. One channel is heard on both sides. Add the card again for the next one.
  Without a pick, a card that doesn't say which speaker each channel belongs to gives
  channels 1 and 2.

Mixora uses the devices your system shows: Core Audio on macOS, WASAPI on Windows, and
PipeWire or PulseAudio on Linux. An ASIO driver itself is not opened; pick the
card's Windows device instead, which may have fewer channels or show them as pairs. Dante and similar
networks work through their virtual sound card, and JACK programs through PipeWire.
If a device does not say how many channels it has, eight are offered, and
**Not playing** tells you if the one you picked is not there.

### Send someone everything but themselves

A caller who hears their own voice come back late cannot talk. A **mix-minus** is the
show without them:

1. In **Audio buses**, open **Mix-minus**.
2. Next to a bus from **A** to **G**, pick **Master without** and their name.
3. Play the bus on the device that feeds them, or pick it for the **Stream**,
   **Recording** or **Replay**.

Inputs you add later join the mix by themselves, so nothing needs to be switched on.
Its fader is separate from the master's. [Guests](guests.md) never hear themselves on any
bus, so they do not need this.

### Record several mixes at once

Tick more than one bus for an output and each becomes a stereo track of its own, like
separate layers in a cake: **Master** with **A** for the voices alone, so an editor can
still change the music afterwards. Tracks are in the order of the list, **Master** first.

- Players play the first track. Editing software shows them all.
- SRT and HLS carry every track. RTMP and WHIP have room for one and take the first.
- With no bus ticked, the output has no sound.

If a device is unplugged, **Not playing** appears beside its bus. Mixora tries it
again every two seconds, and recordings and streams of that bus continue.

## Meet a loudness target

Peaks show whether sound distorts, not how loud it feels. Loudness is measured in
**LUFS**, by the broadcast standard EBU R128. European television asks for -23 LUFS;
streaming sites often turn sound to about -14 LUFS.

1. Click **Audio buses** and then **Reset** beside the bus when the show starts.
2. Watch the number: it is the loudness since then, and long pauses do not count.
3. Raise or lower the fader of the bus until it settles at your target.

Hover over the number for the last 3 seconds, this moment, the range between quiet and
loud parts, and the true peak. Keep the true peak below -1 dBTP. The bottom bar
shows the last 3 seconds of the master bus.

## Follow the picture

Click **Edit** on the tile and tick **Heard only while on Program**. The sound
then fades in and out with the picture, and also plays while the input is an overlay.

## Fix sound that is ahead of the picture

Click **Edit** on the tile and raise **Delay** until lips and voice match, up to
2000 ms.

## Clean up a voice

Click **Edit** on the tile, change these and click **Apply**:

- **Bass**, **Middle** and **Treble** make each range louder or quieter, by up
  to 15 dB. Lower the bass if a voice sounds boomy.
- **Noise gate** silences the input while nobody is talking. Set **Silent below**
  just above the level of the room noise. If it cuts off words, lower it.
- **Compressor** evens out loud and quiet speech. Sound over **Above** is turned
  down: at 3:1, 3 dB too loud becomes 1 dB. **Make up** then raises everything.

They work in that order, before the fader, and are saved with the show.

## If a device is unplugged

If a microphone is unplugged, its tile shows **Source error · Retry** and the
other sounds continue.
