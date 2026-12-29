// Mesh WebRTC call: one RTCPeerConnection per remote peer.
//
// Negotiation rule: the peer who joins later sends the offer to everyone
// already in the room, and is the only side that ever offers on that
// connection (including ICE restarts). That avoids offer collisions without
// "perfect negotiation" bookkeeping.
//
// Each connection has one audio and one video transceiver from the start.
// Turning the camera on or off swaps the track with replaceTrack(), so no
// renegotiation is needed.

export class Call {
  /**
   * @param {object} opts
   * @param {object} opts.signaling   Signaling instance (or compatible)
   * @param {RTCIceServer[]} opts.iceServers
   * @param {MediaStream} opts.localStream  stream with the microphone track
   * @param {Function} [opts.RTCPeerConnectionImpl]
   * @param {Function} [opts.MediaStreamImpl]
   * @param {Function} [opts.onChange] called with the peers map after any change
   */
  constructor({
    signaling,
    iceServers = [],
    localStream,
    RTCPeerConnectionImpl = globalThis.RTCPeerConnection,
    MediaStreamImpl = globalThis.MediaStream,
    onChange = () => {},
  }) {
    this.sig = signaling;
    this.iceServers = iceServers;
    this.localStream = localStream;
    this.PC = RTCPeerConnectionImpl;
    this.MS = MediaStreamImpl;
    this.onChange = onChange;
    this.selfId = null;
    this.peers = new Map();
    this.micOn = true;
    this.videoTrack = null;

    signaling
      .on('welcome', (m) => this.onWelcome(m))
      .on('peer_joined', (m) => this.onPeerJoined(m))
      .on('peer_left', (m) => this.removePeer(m.id))
      .on('signal', (m) => this.onSignal(m))
      .on('media', (m) => this.onMedia(m))
      .on('reconnecting', () => this.closeAll());
  }

  get audioTrack() {
    return this.localStream ? this.localStream.getAudioTracks()[0] || null : null;
  }

  onWelcome({ you, peers }) {
    this.closeAll();
    this.selfId = you;
    for (const info of peers) this.addPeer(info, true);
    this.sig.media(this.micOn, Boolean(this.videoTrack));
    this.changed();
  }

  onPeerJoined({ peer }) {
    this.addPeer(peer, false);
    this.changed();
  }

  onMedia({ id, audio, video }) {
    const p = this.peers.get(id);
    if (!p) return;
    p.info = { ...p.info, audio, video };
    this.changed();
  }

  addPeer(info, initiator) {
    this.removePeer(info.id, false);
    const pc = new this.PC({ iceServers: this.iceServers });
    const peer = {
      info: { ...info },
      pc,
      initiator,
      stream: new this.MS(),
      pendingCandidates: [],
      state: 'connecting',
    };
    this.peers.set(info.id, peer);

    pc.onicecandidate = (e) => {
      if (e.candidate) this.sig.signal(info.id, { candidate: e.candidate });
    };
    pc.ontrack = (e) => {
      if (!peer.stream.getTracks().includes(e.track)) peer.stream.addTrack(e.track);
      this.changed();
    };
    pc.onconnectionstatechange = () => {
      peer.state = pc.connectionState;
      if (pc.connectionState === 'failed' && initiator && pc.restartIce) {
        pc.restartIce();
        this.makeOffer(peer, { iceRestart: true });
      }
      this.changed();
    };

    if (initiator) {
      const streams = this.localStream ? [this.localStream] : [];
      pc.addTransceiver(this.audioTrack || 'audio', { direction: 'sendrecv', streams });
      pc.addTransceiver(this.videoTrack || 'video', { direction: 'sendrecv', streams });
      this.makeOffer(peer);
    }
    return peer;
  }

  async makeOffer(peer, options) {
    try {
      const offer = await peer.pc.createOffer(options);
      await peer.pc.setLocalDescription(offer);
      this.sig.signal(peer.info.id, { description: peer.pc.localDescription });
    } catch (err) {
      console.warn('offer failed', err);
    }
  }

  async onSignal({ from, data }) {
    const peer = this.peers.get(from);
    if (!peer || !data) return;
    const { pc } = peer;
    try {
      if (data.description) {
        const desc = data.description;
        if (desc.type === 'offer') {
          if (peer.initiator) return; // only the joiner offers
          await pc.setRemoteDescription(desc);
          this.attachLocalTracks(pc);
          const answer = await pc.createAnswer();
          await pc.setLocalDescription(answer);
          this.sig.signal(from, { description: pc.localDescription });
        } else if (desc.type === 'answer') {
          await pc.setRemoteDescription(desc);
        }
        await this.flushCandidates(peer);
      } else if (data.candidate) {
        if (pc.remoteDescription) await pc.addIceCandidate(data.candidate);
        else peer.pendingCandidates.push(data.candidate);
      }
    } catch (err) {
      console.warn('signal handling failed', err);
    }
  }

  async flushCandidates(peer) {
    const queued = peer.pendingCandidates.splice(0);
    for (const c of queued) {
      try {
        await peer.pc.addIceCandidate(c);
      } catch (err) {
        console.warn('candidate failed', err);
      }
    }
  }

  /** On the answering side, send our tracks on the transceivers the offer created. */
  attachLocalTracks(pc) {
    for (const t of pc.getTransceivers()) {
      const kind = t.receiver && t.receiver.track && t.receiver.track.kind;
      if (kind !== 'audio' && kind !== 'video') continue;
      t.direction = 'sendrecv';
      const track = kind === 'audio' ? this.audioTrack : this.videoTrack;
      t.sender.replaceTrack(track);
      if (this.localStream && t.sender.setStreams) t.sender.setStreams(this.localStream);
    }
  }

  setMic(on) {
    this.micOn = on;
    const track = this.audioTrack;
    if (track) track.enabled = on;
    this.sig.media(on, Boolean(this.videoTrack));
    this.changed();
  }

  /**
   * Start, switch or stop sending video. Pass null to turn the camera off.
   * Uses replaceTrack on the existing video transceiver: no renegotiation.
   */
  async setVideoTrack(track) {
    const old = this.videoTrack;
    this.videoTrack = track;
    if (old && old !== track) old.stop();
    for (const peer of this.peers.values()) {
      const t = peer.pc
        .getTransceivers()
        .find((x) => x.receiver && x.receiver.track && x.receiver.track.kind === 'video');
      if (!t) continue;
      try {
        await t.sender.replaceTrack(track);
      } catch (err) {
        console.warn('replaceTrack failed', err);
      }
    }
    this.sig.media(this.micOn, Boolean(track));
    this.changed();
  }

  removePeer(id, notify = true) {
    const peer = this.peers.get(id);
    if (!peer) return;
    peer.pc.onicecandidate = null;
    peer.pc.ontrack = null;
    peer.pc.onconnectionstatechange = null;
    peer.pc.close();
    this.peers.delete(id);
    if (notify) this.changed();
  }

  closeAll() {
    for (const id of [...this.peers.keys()]) this.removePeer(id, false);
    this.changed();
  }

  /** Leave the call and release the microphone. */
  hangUp() {
    this.closeAll();
    if (this.localStream) for (const t of this.localStream.getTracks()) t.stop();
    if (this.videoTrack) this.videoTrack.stop();
    this.videoTrack = null;
  }

  changed() {
    this.onChange(this.peers);
  }
}
