import test from 'node:test';
import assert from 'node:assert/strict';
import { Call } from '../js/call.js';
import { FakePC, FakeSignaling, FakeStream, FakeTrack, flush } from './fakes.js';

function setup() {
  FakePC.instances = [];
  const sig = new FakeSignaling();
  const mic = new FakeTrack('audio');
  const localStream = new FakeStream([mic]);
  const changes = [];
  const call = new Call({
    signaling: sig,
    iceServers: [{ urls: 'stun:x' }],
    localStream,
    RTCPeerConnectionImpl: FakePC,
    MediaStreamImpl: FakeStream,
    onChange: (peers) => changes.push(peers.size),
  });
  return { call, sig, mic, changes };
}

const peer = (id, name = `P${id}`) => ({ id, name, audio: true, video: false });
const signalsTo = (sig, id) => sig.sent.filter((m) => m.type === 'signal' && m.to === id);

test('joiner offers to every existing peer', async () => {
  const { call, sig } = setup();
  sig.emit('welcome', { you: 9, peers: [peer(1), peer(2)] });
  await flush();
  assert.equal(call.peers.size, 2);
  assert.equal(FakePC.instances.length, 2);
  assert.deepEqual(FakePC.instances[0].config, { iceServers: [{ urls: 'stun:x' }] });
  for (const id of [1, 2]) {
    const [offer] = signalsTo(sig, id);
    assert.equal(offer.data.description.type, 'offer');
  }
  // audio + video transceivers, mic attached, no camera yet
  const [audio, video] = FakePC.instances[0].getTransceivers();
  assert.equal(audio.sender.track.kind, 'audio');
  assert.equal(video.kind, 'video');
  assert.equal(video.sender.track, null);
});

test('welcome announces own media state', () => {
  const { sig } = setup();
  sig.emit('welcome', { you: 9, peers: [] });
  assert.deepEqual(sig.sent.at(-1), { type: 'media', audio: true, video: false });
});

test('existing peer waits for the offer, then answers with its mic', async () => {
  const { call, sig, mic } = setup();
  sig.emit('welcome', { you: 1, peers: [] });
  sig.emit('peer_joined', { peer: peer(5) });
  assert.equal(call.peers.size, 1);
  assert.equal(signalsTo(sig, 5).length, 0, 'no offer from the existing peer');

  sig.emit('signal', { from: 5, data: { description: { type: 'offer', sdp: 'o' } } });
  await flush();
  const [answer] = signalsTo(sig, 5);
  assert.equal(answer.data.description.type, 'answer');
  const pc = FakePC.instances[0];
  const audio = pc.getTransceivers().find((t) => t.receiver.track.kind === 'audio');
  assert.equal(audio.direction, 'sendrecv');
  assert.equal(audio.sender.track, mic);
});

test('offerer applies the answer', async () => {
  const { sig } = setup();
  sig.emit('welcome', { you: 9, peers: [peer(1)] });
  await flush();
  sig.emit('signal', { from: 1, data: { description: { type: 'answer', sdp: 'a' } } });
  await flush();
  assert.equal(FakePC.instances[0].remoteDescription.type, 'answer');
});

test('offerer ignores an unexpected offer (no collisions)', async () => {
  const { sig } = setup();
  sig.emit('welcome', { you: 9, peers: [peer(1)] });
  await flush();
  sig.emit('signal', { from: 1, data: { description: { type: 'offer', sdp: 'x' } } });
  await flush();
  assert.equal(FakePC.instances[0].remoteDescription, null);
});

test('ICE candidates before the remote description are queued, then applied', async () => {
  const { sig } = setup();
  sig.emit('welcome', { you: 1, peers: [] });
  sig.emit('peer_joined', { peer: peer(5) });
  sig.emit('signal', { from: 5, data: { candidate: { candidate: 'c1' } } });
  await flush();
  const pc = FakePC.instances[0];
  assert.equal(pc.candidates.length, 0);
  sig.emit('signal', { from: 5, data: { description: { type: 'offer', sdp: 'o' } } });
  await flush();
  assert.deepEqual(pc.candidates, [{ candidate: 'c1' }]);
  sig.emit('signal', { from: 5, data: { candidate: { candidate: 'c2' } } });
  await flush();
  assert.equal(pc.candidates.length, 2);
});

test('local ICE candidates are sent to the peer', () => {
  const { sig } = setup();
  sig.emit('welcome', { you: 9, peers: [peer(1)] });
  FakePC.instances[0].onicecandidate({ candidate: { candidate: 'x' } });
  FakePC.instances[0].onicecandidate({ candidate: null });
  const cands = signalsTo(sig, 1).filter((m) => m.data.candidate);
  assert.equal(cands.length, 1);
});

test('remote tracks are collected per peer', () => {
  const { call, sig } = setup();
  sig.emit('welcome', { you: 9, peers: [peer(1)] });
  const track = new FakeTrack('audio');
  FakePC.instances[0].ontrack({ track });
  FakePC.instances[0].ontrack({ track });
  assert.deepEqual(call.peers.get(1).stream.getTracks(), [track]);
});

test('signals from unknown peers are ignored', async () => {
  const { sig } = setup();
  sig.emit('welcome', { you: 9, peers: [] });
  sig.emit('signal', { from: 99, data: { description: { type: 'offer' } } });
  await flush();
  assert.equal(FakePC.instances.length, 0);
});

test('peer_left closes that connection only', () => {
  const { call, sig } = setup();
  sig.emit('welcome', { you: 9, peers: [peer(1), peer(2)] });
  sig.emit('peer_left', { id: 1 });
  assert.equal(FakePC.instances[0].closed, true);
  assert.equal(FakePC.instances[1].closed, false);
  assert.deepEqual([...call.peers.keys()], [2]);
});

test('media updates change peer info', () => {
  const { call, sig } = setup();
  sig.emit('welcome', { you: 9, peers: [peer(1)] });
  sig.emit('media', { id: 1, audio: false, video: true });
  assert.equal(call.peers.get(1).info.audio, false);
  assert.equal(call.peers.get(1).info.video, true);
});

test('mute disables the mic track and tells others', () => {
  const { call, sig, mic } = setup();
  call.setMic(false);
  assert.equal(mic.enabled, false);
  assert.deepEqual(sig.sent.at(-1), { type: 'media', audio: false, video: false });
  call.setMic(true);
  assert.equal(mic.enabled, true);
});

test('failed connection triggers ICE restart from the offerer', async () => {
  const { sig } = setup();
  sig.emit('welcome', { you: 9, peers: [peer(1)] });
  await flush();
  const pc = FakePC.instances[0];
  pc.connectionState = 'failed';
  pc.onconnectionstatechange();
  await flush();
  assert.equal(pc.restarted, 1);
  const offers = signalsTo(sig, 1).filter((m) => m.data.description);
  assert.equal(offers.length, 2);
});

test('reconnect resets all connections; hang up stops the mic', () => {
  const { call, sig, mic } = setup();
  sig.emit('welcome', { you: 9, peers: [peer(1)] });
  sig.emit('reconnecting', {});
  assert.equal(call.peers.size, 0);
  assert.equal(FakePC.instances[0].closed, true);
  call.hangUp();
  assert.equal(mic.stopped, true);
});

test('camera on sends video to all peers without renegotiating', async () => {
  const { call, sig } = setup();
  sig.emit('welcome', { you: 9, peers: [peer(1), peer(2)] });
  await flush();
  const offersBefore = sig.sent.filter((m) => m.data && m.data.description).length;
  const cam = new FakeTrack('video');
  await call.setVideoTrack(cam);
  for (const pc of FakePC.instances) {
    const v = pc.getTransceivers().find((t) => t.receiver.track.kind === 'video');
    assert.equal(v.sender.track, cam);
  }
  assert.deepEqual(sig.sent.at(-1), { type: 'media', audio: true, video: true });
  assert.equal(sig.sent.filter((m) => m.data && m.data.description).length, offersBefore);
});

test('switching camera stops the old track; off sends null', async () => {
  const { call, sig } = setup();
  sig.emit('welcome', { you: 9, peers: [peer(1)] });
  const front = new FakeTrack('video');
  const back = new FakeTrack('video');
  await call.setVideoTrack(front);
  await call.setVideoTrack(back);
  assert.equal(front.stopped, true);
  await call.setVideoTrack(null);
  assert.equal(back.stopped, true);
  const v = FakePC.instances[0].getTransceivers().find((t) => t.receiver.track.kind === 'video');
  assert.equal(v.sender.track, null);
  assert.deepEqual(sig.sent.at(-1), { type: 'media', audio: true, video: false });
});

test('peers joining later get the current camera track', async () => {
  const { call, sig } = setup();
  sig.emit('welcome', { you: 1, peers: [] });
  const cam = new FakeTrack('video');
  await call.setVideoTrack(cam);
  sig.emit('peer_joined', { peer: peer(5) });
  sig.emit('signal', { from: 5, data: { description: { type: 'offer', sdp: 'o' } } });
  await flush();
  const v = FakePC.instances[0].getTransceivers().find((t) => t.receiver.track.kind === 'video');
  assert.equal(v.sender.track, cam);
});
