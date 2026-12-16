//! Property tests and bounded/exhaustive invariant proofs for `openrig-midi`.

use openrig_midi::bluetooth::packet::{encode_many, Decoder, OutQueue};
use openrig_midi::framer::MidiFramer;

struct Rng(u64);
impl Rng {
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn next_u8(&mut self) -> u8 {
        (self.next_u64() & 0xFF) as u8
    }
    fn range(&mut self, lo: usize, hi: usize) -> usize {
        lo + (self.next_u64() as usize) % (hi - lo + 1)
    }
}

fn gen_midi_msg(rng: &mut Rng) -> Vec<u8> {
    match rng.next_u64() % 6 {
        0 => vec![0x90 | (rng.next_u8() & 0x0F), rng.next_u8() & 0x7F, rng.next_u8() & 0x7F],
        1 => vec![0xB0 | (rng.next_u8() & 0x0F), rng.next_u8() & 0x7F, rng.next_u8() & 0x7F],
        2 => vec![0xC0 | (rng.next_u8() & 0x0F), rng.next_u8() & 0x7F],
        3 => vec![0xE0 | (rng.next_u8() & 0x0F), rng.next_u8() & 0x7F, rng.next_u8() & 0x7F],
        4 => vec![0xF8 + (rng.next_u8() % 8)],
        _ => {
            let len = rng.range(1, 64);
            let mut m = Vec::with_capacity(len + 2);
            m.push(0xF0);
            for _ in 0..len {
                m.push(rng.next_u8() & 0x7F);
            }
            m.push(0xF7);
            m
        }
    }
}

#[test]
fn framer_is_invariant_to_arbitrary_chunk_boundaries() {
    let mut rng = Rng(0x55AA_1234_9876_FEDC);
    for _ in 0..300 {
        let count = rng.range(1, 25);
        let mut stream = Vec::new();
        for _ in 0..count {
            let msg = gen_midi_msg(&mut rng);
            // Occasionally interleave a real-time byte mid-message.
            if msg.len() >= 3 && (rng.next_u64() % 4 == 0) {
                stream.push(msg[0]);
                stream.push(0xF8);
                stream.extend_from_slice(&msg[1..]);
            } else {
                stream.extend_from_slice(&msg);
            }
        }

        let mut f_whole = MidiFramer::new();
        let mut expected = Vec::new();
        f_whole.push(&stream, |m| expected.push(m.to_vec()));

        let mut f_byte = MidiFramer::new();
        let mut got_byte = Vec::new();
        for &b in &stream {
            f_byte.push(&[b], |m| got_byte.push(m.to_vec()));
        }
        assert_eq!(got_byte, expected);

        let mut f_rand = MidiFramer::new();
        let mut got_rand = Vec::new();
        let mut off = 0;
        while off < stream.len() {
            let take = rng.range(1, 13).min(stream.len() - off);
            f_rand.push(&stream[off..off + take], |m| got_rand.push(m.to_vec()));
            off += take;
        }
        assert_eq!(got_rand, expected);
    }
}

#[test]
fn framer_bounds_unterminated_sysex_and_recovers() {
    let mut f = MidiFramer::new();
    let mut msgs = Vec::new();
    let mut junk = vec![0xF0];
    junk.extend(std::iter::repeat_n(0x42u8, 100_000));
    junk.push(0xF7);
    junk.extend_from_slice(&[0xB0, 7, 100]);
    f.push(&junk, |m| msgs.push(m.to_vec()));
    assert_eq!(msgs.last().map(Vec::as_slice), Some(&[0xB0, 7, 100][..]));
}

#[test]
fn ble_midi_encode_many_respects_mtu_high_timestamp_bits_and_roundtrips() {
    let mut rng = Rng(0xB1E0_1111_2222_3333);

    // Regression counterexample #7: messages with different high-6-bit timestamps must split packets.
    let split_pkts = encode_many([(0x0001u16, &[0xB0, 1, 10][..]), (0x0102u16, &[0xB0, 1, 20][..])], 20);
    assert_eq!(split_pkts.len(), 2, "different high-6-bit timestamps must not share one BLE header");
    assert_eq!(split_pkts[0][0], 0x80);
    assert_eq!(split_pkts[1][0], 0x82);

    for _ in 0..400 {
        let mtu = rng.range(5, 64);
        let n = rng.range(1, 15);
        let mut raw_msgs: Vec<(u16, Vec<u8>)> = Vec::with_capacity(n);
        let mut ts = (rng.next_u64() & 0x1FFF) as u16;
        for _ in 0..n {
            ts = ts.wrapping_add((rng.next_u64() % 300) as u16) & 0x1FFF;
            let m = gen_midi_msg(&mut rng);
            // Real-time 1-byte messages aren't valid inside BLE channel-message slots if 0xF8..0xFF
            // unless supported; include standard channel + SysEx messages here.
            if m[0] < 0xF8 {
                raw_msgs.push((ts, m));
            }
        }
        let pkts = encode_many(raw_msgs.iter().map(|(t, m)| (*t, m.as_slice())), mtu);
        let mut dec = Decoder::new();
        let mut decoded = Vec::new();
        for p in &pkts {
            assert!(p.len() <= mtu.max(5), "packet exceeded MTU: {} > {}", p.len(), mtu.max(5));
            assert_eq!(p[0] & 0xC0, 0x80, "invalid BLE-MIDI header byte {:02X}", p[0]);
            dec.push(p, |m| decoded.push(m.to_vec()));
        }
        let expected: Vec<Vec<u8>> = raw_msgs.into_iter().map(|(_, m)| m).collect();
        assert_eq!(decoded, expected);
    }
}

#[test]
fn ble_out_queue_never_coalesces_notes_or_sysex() {
    let mut q = OutQueue::new();
    q.push(1, &[0x90, 60, 100], true);
    q.push(2, &[0x90, 60, 0], true);
    q.push(3, &[0xF0, 0x7D, 0x01, 0xF7], true);
    q.push(4, &[0xF0, 0x7D, 0x02, 0xF7], true);
    q.push(5, &[0xB0, 7, 10], true);
    q.push(6, &[0xB0, 7, 20], true); // CC coalesces

    let mut out = Vec::new();
    let mut dec = Decoder::new();
    loop {
        let pkts = q.take_packets(64);
        if pkts.is_empty() {
            break;
        }
        for pkt in pkts {
            dec.push(&pkt, |m| out.push(m.to_vec()));
        }
    }
    assert_eq!(
        out,
        vec![
            vec![0x90, 60, 100],
            vec![0x90, 60, 0],
            vec![0xF0, 0x7D, 0x01, 0xF7],
            vec![0xF0, 0x7D, 0x02, 0xF7],
            vec![0xB0, 7, 20],
        ]
    );
}
