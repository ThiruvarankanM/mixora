# Share the work between several people

Each person gets a name, a password and a role. They all control the same show at the
same time, each from their own browser.

1. List the people in a file, such as `users.json`:

   ```json
   [
     {"name": "Dana", "password": "choose-one", "role": "director"},
     {"name": "Ben", "password": "choose-another", "role": "audio"}
   ]
   ```

2. Start Mixora with `mixora --listen 0.0.0.0:8088 --users users.json`.
   `mixora-server` takes the same options.
3. Each person opens `http://<computer address>:8088/` and enters their name and password.

| Role | May change |
|---|---|
| `director` | Everything |
| `audio` | Volume, mute and other sound settings of inputs and buses |
| `graphics` | Titles, HTML graphics, timers, data rows and overlays |
| `viewer` | Nothing, only watch |

The page shows only the controls a person may use, and who else is connected. In the app,
point at **Remote** for the same list. When two people change the same thing, the last
change counts.

- `MIXORA_PASSWORD` still works next to the list. Whoever knows it is a director.
- The file holds the passwords as plain text, so let nobody else read it. The connection is
  not encrypted either: use it only on a network you trust.
- Mixora reads the file when it starts. Browsers remember a login until they are closed.
- The app itself, MIDI, OSC, and the plain TCP port for vMix controllers have no login.
  They may do everything.
