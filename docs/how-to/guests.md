# Bring in guests and phone cameras

Someone with a link can join the show from a browser, on a computer or a phone.
They install nothing. This also turns your own phone into a wireless camera.

## Invite someone

1. Click **+ Add input** and choose **Guest**. Make one for each person.
2. Click **Copy link** on the tile and send it to them.
3. They open the link, allow the camera and microphone, and click **Join**.
4. When you are ready for them, click **Let in** on the tile.

Their browser warns that the connection is not private, because Mixora makes its own
certificate. They choose **Advanced** and go on to the page. To avoid the warning,
[use your own certificate](#use-your-own-certificate).

Guests can pick another camera or microphone and mute themselves at any time. If the
connection drops, the page joins again by itself.

## Keep guests in the waiting room

A new guest starts in the waiting room. You see their picture and they follow the show,
but nobody hears them. Their page tells them so.

- **Let in** lets everyone hear them. Taking a guest to Program lets them in too.
- **Make wait** sends them back. This is not possible while they are on air.

The guest's page always says whether they are waiting, in the show or on air.

## Write with a guest

Click **Chat** on the tile to write to that guest, for example "You are on in five
minutes". They read and answer below the picture on their page, even before they join.
The button says how many new messages there are.

Each guest only sees their own messages. Mixora keeps the last 100 for each guest until
the show is closed, and does not save them in the show file.

## What guests see and hear

While they are in the show, guests see Program and hear everyone but themselves, so
they get no echo of their own voice. The picture is up to 960 pixels wide and 30 frames
per second, however many guests are watching.

Ask guests to wear headphones, or their microphone may pick up the show. On a phone that
is only a camera, click **Show sound on** to turn the sound off.

Guests hear the master mix. To send a guest something else, such as a mix without music:

1. Click **Audio buses** in the top bar and switch the inputs they should hear to a bus, such as **A**.
2. In the guest's row, change **Hears Master** to that bus.

## Check their connection

While a guest is in the show, their tile says how well they are connected, such as
`42 ms · 2.1 Mb/s · 0% lost`:

- **Time:** how long data takes to reach the guest and come back. Above 300 ms, people
  start to talk over each other.
- **Rate:** how much picture and sound arrives from the guest each second.
- **Lost:** how much gets lost on the way, in the worse direction. Above 2%, you may see
  or hear gaps.

The line changes colour when the time or the loss is too high. Point at it to see both
directions and the size of the guest's picture. Browsers send a smaller picture when the
connection is poor.

If a connection is bad, ask the guest to move closer to their router, use a cable, or
close other programs that use the network.

Scripts can read the same numbers from the [diagnostics](../api.md#timing-diagnostics).

## How many guests

Mixora sets no limit. Your computer and your connection do.

- **Computer:** eight guests in Chrome used about three quarters of one processor core of
  an Apple M5 and dropped no Program frames. That is about 8% of a core for each guest.
- **Upload:** up to 1.4 Mb/s for each guest, less while the picture is still.
- **Download:** what the guests send, often 1 to 3 Mb/s each.

To see how your computer copes, look at **Dropped** at the bottom of the window while
guests join. See [Find the cause of dropped frames](health.md).

## Keep the link private

Anyone with the link can be that guest. If two people open the same link, the last one
to click **Join** gets the place. The link stays in the show file.

To make an old link stop working, click **Source** on the tile and choose **Guest**
again. The input keeps its name, place and sound. The guest needs the new link.

The page only lets people join and write to you. It cannot control the show.

## On the same network

Guests need to reach this computer on port 8443, over both TCP and UDP. If your computer
asks whether Mixora may accept connections or use the local network, allow it.

A guest who sees the page but stays at "Joining…" is usually stopped by a firewall that
blocks UDP.

## Over the Internet

1. In your router, forward port 8443 to this computer, for both TCP and UDP.
2. Start Mixora with your public address or name: `mixora --guest-host studio.example.com`.
   The links then use it.

Some company networks and mobile providers block this kind of connection. Those guests
need another network.

To use another port, start Mixora with `--guests 0.0.0.0:9443`.

## Use your own certificate

If you have a certificate for your name, save it as `guests.crt` and its key as
`guests.key`, both in PEM format, in Mixora's settings folder:

| System | Folder |
|---|---|
| Windows | `%APPDATA%\Mixora` |
| macOS | `~/Library/Application Support/Mixora` |
| Linux | `~/.config/Mixora` |

Then start Mixora again with `--guest-host` and that name.

## Without a window

`mixora-server --guests 0.0.0.0:8443` lets guests join too. Add an input with the
[API](../api.md#actions) and a secret `key` of your own, and `"waiting": true` to start in the
waiting room. The link is
`https://<address>:8443/join/<key>`. Programs that send WHIP can use
`https://<address>:8443/whip/<key>`.
