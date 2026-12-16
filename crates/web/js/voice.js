// Intercom for browsers: 20 ms Opus frames over the app's WebSocket. The
// Android app does this natively so it keeps working with the screen off.
(() => {
  const RATE = 48000, FRAME = 960;
  const WORKLET = `
    class Mic extends AudioWorkletProcessor {
      constructor() { super(); this.buf = new Float32Array(${FRAME}); this.n = 0; }
      process(inputs) {
        const ch = inputs[0][0];
        if (ch) for (let i = 0; i < ch.length; i++) {
          this.buf[this.n++] = ch[i];
          if (this.n === ${FRAME}) { this.port.postMessage(this.buf.slice()); this.n = 0; }
        }
        return true;
      }
    }
    class Speaker extends AudioWorkletProcessor {
      constructor() {
        super();
        this.src = new Map();
        this.port.onmessage = ({ data }) => {
          let s = this.src.get(data.id);
          if (!s) this.src.set(data.id, (s = { q: [], at: 0, len: 0, on: false }));
          s.q.push(data.pcm); s.len += data.pcm.length;
          while (s.len > ${RATE} * 0.4) { s.len -= s.q.shift().length - s.at; s.at = 0; }
        };
      }
      process(_, outputs) {
        const out = outputs[0][0];
        for (const [id, s] of this.src) {
          // Wait for three frames before starting, so network jitter stays inaudible.
          if (!s.on && s.len < ${FRAME} * 3) continue;
          s.on = true;
          for (let i = 0; i < out.length; i++) {
            if (!s.q.length) { s.on = false; s.len = 0; break; }
            out[i] += s.q[0][s.at++]; s.len--;
            if (s.at === s.q[0].length) { s.q.shift(); s.at = 0; }
          }
        }
        for (let i = 0; i < out.length; i++) out[i] = Math.tanh(out[i]);
        for (let c = 1; c < outputs[0].length; c++) outputs[0][c].set(out);
        return true;
      }
    }
    registerProcessor('moto-mic', Mic);
    registerProcessor('moto-speaker', Speaker);`;

  let ctx, stream, encoder, speaker, muted = false, seq = 0, hang = 0;
  const peers = new Map();

  window.MotoVoice = {
    supported: () => 'AudioEncoder' in window && 'AudioWorkletNode' in window && !!navigator.mediaDevices,

    async start(send) {
      await MotoVoice.stop();
      stream = await navigator.mediaDevices.getUserMedia({
        audio: { echoCancellation: true, noiseSuppression: true, autoGainControl: true, channelCount: 1 },
      });
      ctx = new AudioContext({ sampleRate: RATE, latencyHint: 'interactive' });
      const url = URL.createObjectURL(new Blob([WORKLET], { type: 'text/javascript' }));
      await ctx.audioWorklet.addModule(url);
      URL.revokeObjectURL(url);
      seq = 0;
      encoder = new AudioEncoder({
        output: (chunk) => {
          const b = new Uint8Array(2 + chunk.byteLength);
          b[0] = seq & 255; b[1] = (seq >> 8) & 255;
          seq = (seq + 1) & 0xffff;
          chunk.copyTo(b.subarray(2));
          send(b);
        },
        error: (e) => console.error('encoder', e),
      });
      encoder.configure({ codec: 'opus', sampleRate: RATE, numberOfChannels: 1, bitrate: 24000, opus: { application: 'voip', frameDuration: 20000 } });
      const mic = new AudioWorkletNode(ctx, 'moto-mic');
      let ts = 0;
      mic.port.onmessage = ({ data }) => {
        ts += 20000;
        let e = 0;
        for (const x of data) e += x * x;
        // Send speech plus half a second of tail, nothing during silence.
        hang = Math.sqrt(e / FRAME) > 0.008 ? 25 : hang - 1;
        if (muted || hang <= 0 || !encoder || encoder.state !== 'configured' || encoder.encodeQueueSize > 5) return;
        const a = new AudioData({ format: 'f32', sampleRate: RATE, numberOfFrames: FRAME, numberOfChannels: 1, timestamp: ts, data });
        encoder.encode(a);
        a.close();
      };
      const zero = ctx.createGain();
      zero.gain.value = 0;
      ctx.createMediaStreamSource(stream).connect(mic).connect(zero).connect(ctx.destination);
      speaker = new AudioWorkletNode(ctx, 'moto-speaker', { numberOfInputs: 0, outputChannelCount: [2] });
      speaker.connect(ctx.destination);
      await ctx.resume();
    },

    receive(id, opus) {
      if (!speaker) return;
      let p = peers.get(id);
      if (!p || p.dec.state !== 'configured') {
        p = { t: 0, at: 0 };
        p.dec = new AudioDecoder({
          output: (a) => {
            const pcm = new Float32Array(a.numberOfFrames);
            a.copyTo(pcm, { planeIndex: 0, format: 'f32-planar' });
            a.close();
            if (speaker) speaker.port.postMessage({ id, pcm }, [pcm.buffer]);
          },
          error: () => peers.delete(id),
        });
        p.dec.configure({ codec: 'opus', sampleRate: RATE, numberOfChannels: 1 });
        peers.set(id, p);
      }
      p.at = Date.now();
      p.t += 20000;
      p.dec.decode(new EncodedAudioChunk({ type: 'key', timestamp: p.t, data: opus }));
    },

    talking: () => JSON.stringify([...peers].filter(([, p]) => Date.now() - p.at < 400).map(([id]) => id)),
    micActive: () => !!stream && !muted && hang > 0,
    mute(m) { muted = m; },

    async stop() {
      stream?.getTracks().forEach((t) => t.stop());
      peers.forEach((p) => p.dec.state !== 'closed' && p.dec.close());
      peers.clear();
      if (encoder && encoder.state !== 'closed') encoder.close();
      const c = ctx;
      stream = encoder = speaker = ctx = null;
      muted = false; hang = 0;
      if (c) await c.close().catch(() => {});
    },
  };
})();
