const { spawn, execFileSync } = require("node:child_process");
const fs = require("node:fs");

const dir = fs.mkdtempSync(require("node:os").tmpdir() + "/mixora-");
const file = dir + "/long.mp4";
const motion = process.env.MIXORA_PROFILE === "motion";
const duration = motion ? 90 : 14400;
console.log({ motion, duration });
const colors = ["red", "blue", "lime", "yellow"];
// The always-visible 1/4-scale overlay carries an 11-bit source frame
// number and a white reference cell. The 30-second fixture wraps at 1800.
const frameCode = [
    "drawbox=x=192:y=144:w=1536:h=64:color=black:t=fill",
    ...Array.from({length: 11}, (_, bit) =>
        `drawbox=x=${192 + bit * 128}:y=144:w=128:h=64:color=white:t=fill:enable='bitand(n,${2 ** bit})'`
    ),
    "drawbox=x=1600:y=144:w=128:h=64:color=white:t=fill",
].join(",");
for (const color of colors) {
    // Input 3 is the persistent center overlay. Embed both markers in
    // that clip so they share a demuxer and loop together across cuts.
    const markers =
        color === "lime"
            ? [
                  "-f",
                  "lavfi",
                  "-i",
                  "aevalsrc=0.4*sin(2*PI*880*t)*lt(mod(t\\,1)\\,0.2):s=48000:d=30",
                  "-c:a",
                  "aac",
                  "-vf",
                  frameCode + ",drawbox=x=880:y=460:w=160:h=160:color=white:t=fill:enable=lt(mod(t\\,1)\\,0.2)",
              ]
            : [];
    execFileSync("ffmpeg", [
        "-v",
        "error",
        "-f",
        "lavfi",
        "-i",
        motion && color !== "lime"
            ? "testsrc2=size=1920x1080:rate=60:duration=30,hue=h=" +
              colors.indexOf(color) * 75
            : "color=c=" + color + ":s=1920x1080:r=60:d=30",
        ...markers,
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        dir + "/live" + color + ".mp4",
    ]);
}

let finalized = false,
    ended = false,
    missed = false,
    switches = 0;
const url = "rtmp://127.0.0.1:25937/live/test";
const recv = spawn(
    "ffmpeg",
    [
        "-y",
        "-nostdin",
        "-loglevel",
        "error",
        "-listen",
        "1",
        "-i",
        url,
        "-map",
        "0",
        "-c",
        "copy",
        dir + "/stream.flv",
    ],
    { stdio: "inherit" },
);
// Wait for the receiver to drain and close its file before inspecting it.
const receiverClosed = new Promise((resolve) => {
    recv.once("close", (code, signal) => resolve({ code, signal }));
});
let start, tick;
const startup = setTimeout(() => {
    console.error("No RTMP transmission");
    server.kill();
    process.exitCode = 1;
}, 60000);
const server = spawn(
    "target/release/mixora-server",
    ["--listen", "127.0.0.1:0"],
    { stdio: ["ignore", "pipe", "inherit"] },
);
const timeout = setTimeout(
    () => {
        server.kill();
        process.exitCode = 1;
    },
    (duration + 90) * 1000,
);
server.stdout.on("data", (data) => console.log(data.toString()));
server.stdout.once("data", (data) => {
    const ws = new WebSocket(data.toString().match(/ws:\/\/\S+/)[0]);
    const send = (action) =>
        ws.send(JSON.stringify({ method: "apply", action }));
    const add = (name, source) => send({ action: "add_input", name, source });
    ws.onmessage = ({ data }) => {
        const m = JSON.parse(data);
        if (m.type === "error" || m.error) {
            console.error(m);
            process.exitCode = 1;
            server.kill();
            return;
        }
        if (m.type === "state") {
            for (const name of colors)
                add(name, {
                    type: "video",
                    path: dir + "/live" + name + ".mp4",
                    playback: { playing: true, looping: true },
                });
            send({ action: "set_program", input: 1 });
            send({ action: "set_preview", input: 2 });
            send({
                action: "set_transform",
                input: 3,
                transform: { scale: 0.25 },
            });
            send({ action: "set_overlay", channel: 8, input: 3 });
            send({
                action: "set_transform",
                input: 4,
                transform: { scale: 0.2, x: 0.35, y: 0.35 },
            });
            send({ action: "set_overlay", channel: 7, input: 4 });

            setTimeout(() => {
                send({ action: "start_recording", path: file });
                send({ action: "start_streaming", destinations: [url] });
            }, 1800);
        }
        if (m.event === "transition_completed") switches++;
        if (m.type === "diagnostics") {
            const d = m.data;
            missed ||= !!(
                d.dropped ||
                (process.env.MIXORA_GPU_NV12 === "1" &&
                    [d.outputs.recording, d.outputs.streaming].some(
                        (o) =>
                            o?.video_factory !== "vtenc_h264" &&
                            o?.input_format !== "NV12",
                    )) ||
                d.failed_inputs.length ||
                d.outputs.recording?.skipped ||
                d.outputs.streaming?.skipped ||
                !d.outputs.recording ||
                !d.outputs.streaming ||
                d.sources.some((s) => s.late > 0) ||
                d.sources.filter((s) => s.received > 0).length < 4
            );
        }
        if (m.type === "diagnostics" || m.event === "recording_finalized")
            console.log(data);
        else if (
            !["state", "ok", "event", "result"].includes(m.type) &&
            !["transition_position_changed", "audio_levels"].includes(m.event)
        )
            console.log(Date.now(), data.slice(0, 850));
        if (
            m.event === "destination_changed" &&
            m.status === "transmitting" &&
            !start
        ) {
            clearTimeout(startup);
            start = performance.now();
            let n = 0;
            ws.send(JSON.stringify({ method: "get_diagnostics", id: 0 }));
            tick = setInterval(() => {
                if (n++ % 12 === 0 || motion)
                    ws.send(
                        JSON.stringify({ method: "get_diagnostics", id: n }),
                    );
                if (performance.now() - start >= duration * 1000) {
                    ended = true;
                    clearInterval(tick);
                    ws.send(
                        JSON.stringify({ method: "get_diagnostics", id: n }),
                    );
                    send({ action: "stop_recording" });
                    send({ action: "stop_streaming" });
                } else
                    send({
                        action: "transition",
                        kind: "fade",
                        duration_ms: 500,
                    });
            }, 5000);
        }
        if (m.event === "recording_finalized") {
            finalized = !m.result.error;
            setTimeout(() => {
                ws.close();
                server.kill("SIGINT");
            }, 600);
        }
    };
});
server.on("exit", async (code) => {
    clearTimeout(startup);
    clearTimeout(timeout);
    clearInterval(tick);
    const drain = setTimeout(() => {
        console.error("RTMP receiver did not drain within 10 seconds");
        process.exitCode = 1;
        recv.kill("SIGKILL");
    }, 10000);
    const receiver = await receiverClosed;
    clearTimeout(drain);
    console.log({ receiver });
    if (receiver.code !== 0) process.exitCode = 1;
    console.log({ code, finalized, ended, missed, switches });
    if (
        code !== 0 ||
        !finalized ||
        !ended ||
        missed ||
        switches < (motion ? 16 : 2800)
    )
        process.exitCode = 1;
    const outputs = [file, dir + "/stream.flv"];
    for (const path of outputs) {
        console.log("Measuring", path);
        try {
            const info = JSON.parse(
                execFileSync("ffprobe", [
                    "-v",
                    "error",
                    "-show_entries",
                    "stream=codec_name,width,height:format=duration",
                    "-of",
                    "json",
                    path,
                ]),
            );
            console.log(info);
            if (
                !(Number(info.format.duration) >= duration - 1) ||
                !info.streams.some((s) => s.width === 1920 && s.height === 1080) ||
                !info.streams.some((s) => s.codec_name === "aac")
            )
                process.exitCode = 1;
            execFileSync("python3", ["scripts/measure-sync.py", String(duration), path], {
                stdio: "inherit",
            });
        } catch (error) {
            // A corrupt recording must not suppress the receiver's measurements.
            console.error("Delivery check failed for", path, error.message);
            process.exitCode = 1;
        }
    }
});
