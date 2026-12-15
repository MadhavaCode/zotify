# Checks a capture of everything Zotify's audio player sent (ZOTIFY_TEST_CAPTURE=FILE) against
# the songs decoded on their own: MP3 by libmpg123, Opus by libopus with an Ogg reader written
# apart from the player's. Every frame must match (Opus: within 1e-6, as libopus settles after
# a seek), the stream must run on with no gaps, joins between songs must be sample-exact, and
# rewrites (volume changes) must carry the same audio.
# Usage: python3 -I tools/audio/verify.py CAPTURE SONGS_DIR target/quick/examples/stream_probe
# (songs missing from SONGS_DIR are fetched there as ID.mp3).
import struct, sys, subprocess, os, array, ctypes as C
cap, songs_dir, probe = sys.argv[1], sys.argv[2], sys.argv[3]
recs = []
d = open(cap, 'rb').read(); i = 0
while i < len(d):
    kind = d[i]; epoch, index, frames, frame0 = struct.unpack_from('<IqIq', d, i + 1); i += 1 + 4 + 8 + 4 + 8
    n = d[i]; sid = d[i + 1:i + 1 + n].decode(); i += 1 + n
    samples = array.array('f'); samples.frombytes(d[i:i + frames * 8]); i += frames * 8
    recs.append((kind, epoch, index, frames, frame0, sid, samples))
ids = sorted({r[5] for r in recs if r[5]})
urls = dict(l.split('\t') for l in subprocess.run([probe] + ids, capture_output=True, text=True).stdout.split('\n') if l)
L = C.CDLL("libmpg123.so.0")
L.mpg123_new.restype = C.c_void_p; L.mpg123_new.argtypes = [C.c_char_p, C.POINTER(C.c_int)]
for f in ['mpg123_open_feed', 'mpg123_format_none']: getattr(L, f).argtypes = [C.c_void_p]
L.mpg123_param2.argtypes = [C.c_void_p, C.c_int, C.c_long, C.c_double]
L.mpg123_format.argtypes = [C.c_void_p, C.c_long, C.c_int, C.c_int]
L.mpg123_feed.argtypes = [C.c_void_p, C.c_char_p, C.c_size_t]
L.mpg123_read.argtypes = [C.c_void_p, C.c_void_p, C.c_size_t, C.POINTER(C.c_size_t)]
L.mpg123_set_filesize64.argtypes = [C.c_void_p, C.c_int64]
L.mpg123_init()
O = C.CDLL("libopus.so.0")
O.opus_decoder_create.restype = C.c_void_p; O.opus_decoder_create.argtypes = [C.c_int32, C.c_int, C.POINTER(C.c_int)]
O.opus_decode_float.argtypes = [C.c_void_p, C.c_char_p, C.c_int32, C.POINTER(C.c_float), C.c_int, C.c_int]
O.opus_packet_get_nb_samples.argtypes = [C.c_char_p, C.c_int32, C.c_int32]
def decode_opus(data):
    # Written apart from the player's own reading (RFC 7845): every packet decoded in order,
    # the pre-skip dropped, the end cut where the last page says, time from the first page's start.
    i = 0; packets = []; partial = b''; serial = None; head = None; ends = []
    while i + 27 <= len(data):
        assert data[i:i+4] == b'OggS', i
        flags = data[i+5]; g, ser = struct.unpack_from('<qI', data, i+6); n = data[i+26]
        lac = data[i+27:i+27+n]; body = data[i+27+n:i+27+n+sum(lac)]; i += 27 + n + sum(lac)
        if serial is None: serial = ser
        if ser != serial: continue
        if not flags & 1: partial = b''
        at = 0; done = []
        for l in lac:
            partial += body[at:at+l]; at += l
            if l < 255: done.append(partial); partial = b''
        for p in done:
            if head is None: head = p
            elif p.startswith(b'OpusTags'): pass
            else: packets.append(p)
        if done and not done[-1].startswith(b'Opus'): ends.append((len(packets), g, flags & 4))
    pre_skip = struct.unpack_from('<H', head, 10)[0]; gain = struct.unpack_from('<h', head, 16)[0]
    assert gain == 0 and head[18] == 0
    first_count, first_g, _ = ends[0]
    counts = [O.opus_packet_get_nb_samples(p, len(p), 48000) for p in packets]
    origin = first_g - sum(counts[:first_count])
    end_g = ends[-1][1]
    e = C.c_int(); dec = O.opus_decoder_create(48000, 2, C.byref(e)); buf = (C.c_float * 11520)(); out = array.array('f')
    for p in packets:
        k = O.opus_decode_float(dec, p, len(p), buf, 5760, 0); assert k > 0
        out.extend(buf[:k * 2])
    total = end_g - origin
    return out[pre_skip * 2:total * 2]
def decode(path):
    if open(path, 'rb').read(4) == b'OggS':
        return decode_opus(open(path, 'rb').read())
    data = open(path, 'rb').read(); e = C.c_int(); h = L.mpg123_new(None, C.byref(e))
    L.mpg123_param2(h, 2, 0x20 | 0x40 | 0x8 | 0x2000, 0); L.mpg123_format_none(h)
    for r in (8000, 11025, 12000, 16000, 22050, 24000, 32000, 44100, 48000): L.mpg123_format(h, r, 2, 0x200)
    L.mpg123_open_feed(h); L.mpg123_set_filesize64(h, len(data))
    out = C.create_string_buffer(65536); done = C.c_size_t(); pcm = bytearray(); pos = 0
    while True:
        r = L.mpg123_read(h, out, 65536, C.byref(done)); pcm += out.raw[:done.value]
        if r == -10:
            if pos >= len(data): break
            L.mpg123_feed(h, data[pos:pos + 16384], min(16384, len(data) - pos)); pos += 16384
        elif r in (-12,) : break
        elif r not in (0, -11): return None
    a = array.array('f'); a.frombytes(bytes(pcm)); return a
ref = {}
for sid in ids:
    path = os.path.join(songs_dir, sid + '.mp3')
    if not os.path.exists(path): subprocess.run(['curl', '-s', '-o', path, urls[sid]], check=True)
    ref[sid] = decode(path)
    if ref[sid] is None: print('not decodable here (left to mpv):', sid)
problems = 0; appends = rewrites = 0; joins = []; worst = {}; song_at = {}; last_rewrite = {}; cuts_seen = 0
opus = {sid: open(os.path.join(songs_dir, sid + '.mp3'), 'rb').read(4) == b'OggS' for sid in ids}
last = {}   # epoch -> (index_end, sid, frame_end)
stream = {} # (epoch, frame index) -> sample pair start, kept as dict of chunks for rewrite checks
written = {}
for kind, epoch, index, frames, frame0, sid, s in recs:
    if kind == 0:
        appends += 1
        r = ref[sid]
        want = r[frame0 * 2:(frame0 + frames) * 2]
        if opus[sid]:
            # The same library: the very same samples (after a seek, the decoder settles first).
            off = max((abs(a - b) for a, b in zip(s, want)), default=0) if len(want) == len(s) else 1
            worst[sid] = max(worst.get(sid, 0), off)
            if off > 1e-6: problems += 1; print('MISMATCH append', sid, 'frame', frame0, 'frames', frames, 'epoch', epoch, 'off', off)
        elif s != want:
            problems += 1; print('MISMATCH append', sid, 'frame', frame0, 'frames', frames, 'epoch', epoch)
        prev = last.get(epoch)
        if prev and index < prev[0] and last_rewrite.get(epoch) == index and (epoch, index - 1) in song_at:
            # A cut: what was queued after [index] was taken back; the stream goes on from there.
            cuts_seen += 1
            psid, pf = song_at[(epoch, index - 1)]
            prev = (index, psid, pf + 1)
        if prev:
            pend, psid, pframe = prev
            if index != pend: problems += 1; print('GAP/OVERLAP in stream', epoch, 'at', index, 'expected', pend)
            if psid == sid and frame0 != pframe: problems += 1; print('SONG JUMP inside', sid, frame0, 'expected', pframe)
            if psid != sid:
                ok = pframe == len(ref[psid]) // 2 and frame0 == 0
                joins.append((psid, sid, ok))
                if not ok: problems += 1; print('JOIN not clean', psid, pframe, len(ref[psid]) // 2, '->', sid, frame0)
        last[epoch] = (index + frames, sid, frame0 + frames)
        for k in range(frames): written[(epoch, index + k)] = (s[2 * k], s[2 * k + 1]); song_at[(epoch, index + k)] = (sid, frame0 + k)
    else:
        rewrites += 1; last_rewrite[epoch] = index + frames
        for k in range(frames):
            if written.get((epoch, index + k)) != (s[2 * k], s[2 * k + 1]):
                problems += 1; print('REWRITE differs at', epoch, index + k); break
print('appends', appends, 'rewrites', rewrites, 'cuts', cuts_seen, 'streams/flushes', len(last), 'joins', joins, 'problems', problems)
print('Opus, largest difference per song:', worst)
print('songs:', {sid: '%.1f s' % (len(ref[sid]) / 2 / 48000) for sid in ids})
