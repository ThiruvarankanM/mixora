# Run Mixora in Docker

The image holds `mixora-server`, which you [run from a browser](server.md). It suits a rented
Linux server, with or without a graphics card.

1. Get the image. Releases have one; you can also build it from the source:

   ```sh
   docker pull ghcr.io/thiruvarankanm/mixora
   docker build -t ghcr.io/thiruvarankanm/mixora https://github.com/ThiruvarankanM/mixora.git
   ```

2. Go to the folder with your media and start the server:

   ```sh
   docker run -d --name mixora --restart unless-stopped \
     --user "$(id -u):$(id -g)" -v "$PWD:/show" \
     -p 8088:8088 -e MIXORA_PASSWORD=choose-one \
     ghcr.io/thiruvarankanm/mixora
   ```

   Your folder is `/show` inside the container. The show is `show.json` in it, and recordings
   with a plain name such as `take.mp4` land there too.
3. Open `http://<server address>:8088/` and enter any user name and the password. The password
   travels unencrypted, so on the Internet put a TLS proxy in front, or publish the port as
   `-p 127.0.0.1:8088:8088` and reach it through `ssh -L 8088:127.0.0.1:8088 <server>`.
4. `docker stop --time 30 mixora` finishes a running recording and stops the server.

## Use the graphics card

Without a graphics card the processor draws the picture. That is enough to try things out, but
not for a real 1080p60 show.

| Card | Add to `docker run` |
| --- | --- |
| NVIDIA, with its driver and the [NVIDIA Container Toolkit](https://docs.nvidia.com/datacenter/cloud-native/container-toolkit/latest/install-guide.html) on the server | `--gpus all` |
| AMD or Intel | `--device /dev/dri --group-add "$(stat -c %g /dev/dri/renderD128)"` |

To see that the card draws, open **Program** in the browser and look at the load of the card with
`nvidia-smi` or your server's own tools.

## Good to know

- Other options of the server go after the image name. They replace the usual ones, so repeat
  those: `… ghcr.io/thiruvarankanm/mixora --show show.json --listen 0.0.0.0:8088 --listen-osc 0.0.0.0:9000`.
- Every port that you open this way needs its own `-p`, with `/udp` for OSC.
- Guests need many network ports. Use `--network host` instead of `-p`, and give `--guests` and
  `--guest-host` as described in [Bring in guests](guests.md).
- The image has no web browser, so web pages and HTML graphics do not work in it, and no
  LibreOffice, so show slides as a PDF. It also has no cameras, sound devices or screens.
