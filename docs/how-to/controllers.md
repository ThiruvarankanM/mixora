# Use a controller made for vMix

Mixora answers the main commands of vMix's published HTTP and TCP APIs. Software
such as Bitfocus Companion, which drives a Stream Deck, can use its vMix
connection to control Mixora.

## Connect Companion

1. Start Mixora with
   `mixora --listen 127.0.0.1:8088 --listen-compat 127.0.0.1:8099`.
2. On the same computer, add the *vMix* connection in Companion.
3. Set the host to `127.0.0.1` and the TCP port to `8099`.

Buttons light up red or green as inputs go to Program and Preview.

The TCP protocol has no password, so Mixora accepts it only from the same
computer.

## Send a web request

Requests go to the `--listen` address:

```sh
curl 'http://127.0.0.1:8088/api/?Function=Fade&Input=2&Duration=500'
curl 'http://127.0.0.1:8088/api/'
```

The second one returns the state of the show as XML. With a password, add
`-u :<password>`.

`Input` is a number, a name or a key from the XML. `0`, or no input, means
Preview.

## What works

| Area | Functions |
|---|---|
| Switching | `Cut`, `CutDirect`, `ActiveInput`, `QuickPlay`, `PreviewInput`, `PreviewInputNext`, `PreviewInputPrevious`, `SetFader` |
| Transitions | `Fade`, `AlphaFade`, `Wipe`, `Slide`, `Zoom`, `Fly`, `Merge`, `Transition1`…, `SetTransitionEffect1`…, `SetTransitionDuration1`… |
| Overlays | `OverlayInput1`…, with `In`, `Out` or `Off` at the end; `OverlayInputAllOff` |
| Sound | `Audio`, `Solo`, `AudioAuto`, `AudioBus`, `MasterAudio` and `BusXAudio`, each also with `On` or `Off`; `SetVolume`, `SetMasterVolume`, `SetBusAVolume`… |
| Clips and lists | `Play`, `Pause`, `PlayPause`, `Loop`, `LoopOn`, `LoopOff`, `Restart`, `SetPosition`, `NextItem`, `PreviousItem`, `NextPicture`, `PreviousPicture`, `SelectIndex` |
| Inputs | `AddInput` with `Video`, `Image` or `AudioFile`; `RemoveInput`, `SetInputName` |
| Titles | `SetText`, `SetImage`, `SetCountdown`, `StartCountdown`, `PauseCountdown`, `SuspendCountdown`, `StopCountdown` |
| Data | `DataSourceNextRow`, `DataSourcePreviousRow`, `DataSourceSelectRow` |
| Outputs | `StartRecording`, `StopRecording`, `StartStopRecording`, `StopMultiCorder`, `StartStreaming`, `StopStreaming`, `StartStopStreaming`, `Snapshot` |
| Scripts and macros | `ScriptStart` with the name of a [script](scripts.md) or macro; `ScriptStop` with the name of a script, `ScriptStopAll` |

Over TCP: `FUNCTION`, `TALLY`, `ACTS`, `XML`, `XMLTEXT`, `SUBSCRIBE`,
`UNSUBSCRIBE`, `PING` and `QUIT`.

Recordings and snapshots go to your Videos folder (Movies on a Mac), named with the
date and time.

Add `Mix=1` to switch the first [mix input](mixes.md), `Mix=2` for the second and so on.
`Mix=0`, or no mix, is the main switcher. `Cut`, `CutDirect`, `ActiveInput`, `PreviewInput`
and the transitions work in a mix; input `0` is then the Preview of that mix. The XML and
the lights (`InputMix2`, `InputPreviewMix2`) call the first mix input mix 2, because the main
switcher is mix 1.

## What does not

- Any other function returns an error and changes nothing. That includes
  `FadeToBlack`, `SetVolumeFade` and `ChangeCountdown`.
- The XML always gives 0 for the position and length of a clip.
- `XMLTEXT` understands simple paths such as `vmix/inputs/input[2]/@title`.

Mixora is not affiliated with vMix. This page follows its published
[HTTP](https://www.vmix.com/help27/DeveloperAPI.html) and
[TCP](https://www.vmix.com/help27/TCPAPI.html) guides, and the open-source
[Companion module](https://github.com/bitfocus/companion-module-studiocoast-vmix).
