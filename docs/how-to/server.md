# Run a show on a computer without a screen

`mixora-server` is Mixora without its window. You run the whole show from a browser.

1. Go to the folder with your media and start the server:

   ```sh
   cd /srv/show
   MIXORA_PASSWORD=choose-one mixora-server --show show.json --listen 0.0.0.0:8088
   ```

   If `show.json` does not exist yet, you start with an empty 1080p60 show.
2. Open `http://<computer address>:8088/` and enter any user name and the password.
3. Open **Set up the show** and add your inputs. Files are on the server, so give their
   path there, such as `intro.mp4` or `/srv/media/intro.mp4`.
4. Click an input for Preview, then **Cut** or **Auto**. Clips and playlists have **Play**,
   **Start again** and **Loop**. The picture at the top shows Program about four times a second,
   without sound.
5. Under **Set up the show** you also start the recording and the stream.
6. Press **Save show**. The next start with the same `--show` brings it all back.

**Source error · Retry** on an input means that Mixora could not open or lost it. Point at
the button for the reason.

- Start the server in the folder of the show file. A path such as `intro.mp4` starts from
  the folder that the server was started in, and after a restart from the show file's.
- Everything else, such as titles and scenes, you can prepare in the app and copy over: the
  server opens the same show files. The [API](../api.md) can change everything too.
- Stop the server with Ctrl+C or, on macOS and Linux, a normal stop signal
  (`kill`, `systemctl stop`). Both finish a recording properly; `kill -9` does not.
- The connection is not encrypted. Use it on a network you trust, or put a TLS proxy in front.
- To give others fewer rights, see [Share the work between several people](operators.md).
  Everyone who can connect sees the addresses of the inputs, also those with a password or a guest
  key in them.
- The server reads [plugins](plugins.md) from `plugins` in the settings folder, or from the folder
  given with `--plugins`. The API can install them.
