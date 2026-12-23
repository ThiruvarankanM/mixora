# Mix the audio

Every input tile has its own audio controls:

- **Fader**: from -96 dB (silent) to +12 dB. 0 dB leaves the sound unchanged.
- **M** mutes the input.
- **S** solos it. While any input is soloed, only soloed inputs are heard, in
  recordings and streams too. Turn it off again before going on.
- **Meter**: green is normal, yellow is above -12 dB and red is above -3 dB.
  Lower the fader if it reaches red.

The **Master** meter in the bottom bar shows the final mix. That mix is what
gets recorded and streamed.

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
