use std::collections::{BTreeMap, HashMap};
use std::net::Ipv4Addr;
use std::time::{Duration, Instant};

use crate::protocol::{parse_xpopup_stream, stream_is_complete, ParsedMessage};

const TCP_FIN: u8 = 0x01;
const TCP_SYN: u8 = 0x02;
const TCP_RST: u8 = 0x04;
const MAX_FLOW_BYTES: usize = 20 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct FlowKey {
    src_ip: u32,
    src_port: u16,
    dst_ip: u32,
    dst_port: u16,
}

struct FlowState {
    src_ip_str: String,
    dst_ip_str: String,
    base_seq: Option<u32>,
    segments: BTreeMap<u32, Vec<u8>>, // keyed by raw seq; ordered relative to base_seq on assemble
    total_bytes: usize,
    last_seen: Instant,
    flushed: bool,
}

impl FlowState {
    fn new(src_ip: u32, dst_ip: u32, base_seq: Option<u32>, now: Instant) -> Self {
        Self {
            src_ip_str: Ipv4Addr::from(src_ip).to_string(),
            dst_ip_str: Ipv4Addr::from(dst_ip).to_string(),
            base_seq,
            segments: BTreeMap::new(),
            total_bytes: 0,
            last_seen: now,
            flushed: false,
        }
    }

    fn add_segment(&mut self, seq: u32, payload: &[u8], now: Instant) {
        self.last_seen = now;
        if payload.is_empty() || self.total_bytes >= MAX_FLOW_BYTES {
            return;
        }
        match self.base_seq {
            None => self.base_seq = Some(seq),
            Some(base) => {
                let rel = seq.wrapping_sub(base);
                if rel > 0x8000_0000 {
                    self.base_seq = Some(seq);
                }
            }
        }
        let replace = match self.segments.get(&seq) {
            None => true,
            Some(prev) => payload.len() > prev.len(),
        };
        if replace {
            let prev_len = self.segments.get(&seq).map(|v| v.len()).unwrap_or(0);
            self.total_bytes = self.total_bytes.saturating_add(payload.len() - prev_len);
            self.segments.insert(seq, payload.to_vec());
        }
    }

    fn assemble(&self) -> Vec<u8> {
        let Some(base) = self.base_seq else {
            return Vec::new();
        };
        if self.segments.is_empty() {
            return Vec::new();
        }
        let mut items: Vec<(u32, &[u8])> = self
            .segments
            .iter()
            .map(|(&seq, data)| (seq.wrapping_sub(base), data.as_slice()))
            .collect();
        items.sort_by_key(|&(rel, _)| rel);

        let mut out = Vec::with_capacity(self.total_bytes);
        let mut cur_end: u32 = 0;
        for (rel, data) in items {
            let mut slice = data;
            let mut start = rel;
            if start < cur_end {
                let overlap = (cur_end - start) as usize;
                if overlap >= slice.len() {
                    continue;
                }
                slice = &slice[overlap..];
                start = cur_end;
            }
            out.extend_from_slice(slice);
            cur_end = start.wrapping_add(slice.len() as u32);
        }
        out
    }
}

pub struct TcpStreamReassembler {
    local_ip_str: String,
    local_ip_u32: u32,
    target_port: u16,
    idle_timeout: Duration,
    flows: HashMap<FlowKey, FlowState>,
    pub packets_matched: u64,
    pub messages_emitted: u64,
}

impl TcpStreamReassembler {
    pub fn new(local_ip: &str, target_port: u16, idle_timeout_sec: u64) -> Self {
        let ip_u32 = local_ip
            .parse::<Ipv4Addr>()
            .map(u32::from)
            .unwrap_or(0);
        Self {
            local_ip_str: local_ip.to_string(),
            local_ip_u32: ip_u32,
            target_port,
            idle_timeout: Duration::from_secs(idle_timeout_sec),
            flows: HashMap::new(),
            packets_matched: 0,
            messages_emitted: 0,
        }
    }

    fn emit_flow(&mut self, key: &FlowKey, remove: bool) -> Vec<ParsedMessage> {
        let mut out = Vec::new();
        if let Some(flow) = self.flows.get_mut(key) {
            if !flow.flushed && !flow.segments.is_empty() {
                let assembled = flow.assemble();
                let msgs = parse_xpopup_stream(
                    &assembled,
                    &flow.src_ip_str,
                    &flow.dst_ip_str,
                    &self.local_ip_str,
                );
                flow.flushed = true;
                self.messages_emitted += msgs.len() as u64;
                out = msgs;
            }
        }
        if remove {
            self.flows.remove(key);
        }
        out
    }

    pub fn feed_raw_packet(&mut self, buf: &[u8], now: Instant) -> Vec<ParsedMessage> {
        let n = buf.len();
        if n < 40 {
            return Vec::new();
        }
        let v_ihl = buf[0];
        if (v_ihl >> 4) != 4 || buf[9] != 6 {
            return Vec::new();
        }
        let ihl = ((v_ihl & 0x0F) as usize) << 2;
        if ihl < 20 || n < ihl + 20 {
            return Vec::new();
        }

        let dst_port = u16::from_be_bytes([buf[ihl + 2], buf[ihl + 3]]);
        if dst_port != self.target_port {
            return Vec::new();
        }

        self.packets_matched += 1;
        let src_port = u16::from_be_bytes([buf[ihl], buf[ihl + 1]]);
        let seq = u32::from_be_bytes([buf[ihl + 4], buf[ihl + 5], buf[ihl + 6], buf[ihl + 7]]);
        let tcp_hdr_len = (((buf[ihl + 12] >> 4) & 0x0F) as usize) << 2;
        let flags = buf[ihl + 13];

        let data_start = ihl + tcp_hdr_len;
        if data_start > n {
            return Vec::new();
        }

        let ip_total_len = u16::from_be_bytes([buf[2], buf[3]]) as usize;
        let data_end = if ip_total_len >= data_start && ip_total_len <= n {
            ip_total_len
        } else {
            n
        };

        let src_ip = u32::from_be_bytes([buf[12], buf[13], buf[14], buf[15]]);
        let dst_ip = u32::from_be_bytes([buf[16], buf[17], buf[18], buf[19]]);
        if src_ip != self.local_ip_u32 && dst_ip != self.local_ip_u32 {
            return Vec::new();
        }

        let key = FlowKey {
            src_ip,
            src_port,
            dst_ip,
            dst_port,
        };

        if (flags & TCP_SYN) != 0 {
            self.flows.insert(
                key,
                FlowState::new(src_ip, dst_ip, Some(seq.wrapping_add(1)), now),
            );
            return Vec::new();
        }

        if !self.flows.contains_key(&key) {
            if data_end <= data_start {
                return Vec::new();
            }
            self.flows
                .insert(key.clone(), FlowState::new(src_ip, dst_ip, None, now));
        }

        let mut emitted = Vec::new();
        if data_end > data_start {
            let payload = &buf[data_start..data_end];
            let should_flush = if let Some(flow) = self.flows.get_mut(&key) {
                if !flow.flushed {
                    flow.add_segment(seq, payload, now);
                    let has_sendend = payload.windows(9).any(|w| w == b"sendend\r\n");
                    has_sendend || (flow.total_bytes >= 100 && stream_is_complete(&flow.assemble()))
                } else {
                    false
                }
            } else {
                false
            };
            if should_flush {
                emitted.extend(self.emit_flow(&key, false));
            }
        }

        if (flags & (TCP_FIN | TCP_RST)) != 0 {
            emitted.extend(self.emit_flow(&key, true));
        }

        emitted
    }

    pub fn sweep_idle_flows(&mut self, now: Instant) -> Vec<ParsedMessage> {
        if self.flows.is_empty() {
            return Vec::new();
        }
        let stale: Vec<FlowKey> = self
            .flows
            .iter()
            .filter(|(_, f)| now.saturating_duration_since(f.last_seen) >= self.idle_timeout)
            .map(|(k, _)| k.clone())
            .collect();
        let mut emitted = Vec::new();
        for k in stale {
            emitted.extend(self.emit_flow(&k, true));
        }
        emitted
    }

    #[cfg(test)]
    pub fn active_flow_count(&self) -> usize {
        self.flows.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn build_ipv4_tcp(
        src_ip: [u8; 4],
        src_port: u16,
        dst_ip: [u8; 4],
        dst_port: u16,
        seq: u32,
        flags: u8,
        payload: &[u8],
        lso_zero: bool,
    ) -> Vec<u8> {
        let total = if lso_zero {
            0u16
        } else {
            (40 + payload.len()) as u16
        };
        let mut pkt = Vec::with_capacity(40 + payload.len());
        pkt.push(0x45);
        pkt.push(0);
        pkt.extend_from_slice(&total.to_be_bytes());
        pkt.extend_from_slice(&[0, 1, 0, 0, 64, 6, 0, 0]);
        pkt.extend_from_slice(&src_ip);
        pkt.extend_from_slice(&dst_ip);
        pkt.extend_from_slice(&src_port.to_be_bytes());
        pkt.extend_from_slice(&dst_port.to_be_bytes());
        pkt.extend_from_slice(&seq.to_be_bytes());
        pkt.extend_from_slice(&0u32.to_be_bytes());
        pkt.push(0x50);
        pkt.push(flags);
        pkt.extend_from_slice(&65535u16.to_be_bytes());
        pkt.extend_from_slice(&[0, 0, 0, 0]);
        pkt.extend_from_slice(payload);
        pkt
    }

    #[test]
    fn test_out_of_order_duplicate_and_noise_filter() {
        let blob_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("rawcap_20260218_213734_983527_S2_blob.bin");
        let blob = std::fs::read(blob_path).expect("S2 blob");

        let mut stream = Vec::new();
        stream.extend_from_slice(b"\r\n\r\nsendfile\r\n");
        stream.extend_from_slice(
            format!("multfileinfo,1,{},1000000\r\nNULL\r\n", blob.len()).as_bytes(),
        );
        stream.extend_from_slice(
            format!("{},0,0,_nextid$$$,MEMORY,20060224,\r\n", blob.len()).as_bytes(),
        );
        stream.extend_from_slice(format!("{},{}\r\n", blob.len(), blob.len()).as_bytes());
        stream.extend_from_slice(&blob);
        stream.extend_from_slice(b"sendend\r\n");

        let mut reasm = TcpStreamReassembler::new("192.168.0.50", 2040, 30);
        let now = Instant::now();

        // Noise packet (MySQL 3306)
        let noise = build_ipv4_tcp([192, 168, 0, 125], 50000, [192, 168, 0, 50], 3306, 1, 0x18, b"SQL", false);
        assert!(reasm.feed_raw_packet(&noise, now).is_empty());
        assert_eq!(reasm.active_flow_count(), 0);

        let c1 = &stream[..400];
        let c2 = &stream[400..1500];
        let c3 = &stream[1500..];
        let base = 10000u32;

        let syn = build_ipv4_tcp([192, 168, 0, 125], 55123, [192, 168, 0, 50], 2040, base - 1, TCP_SYN, b"", false);
        let p1 = build_ipv4_tcp([192, 168, 0, 125], 55123, [192, 168, 0, 50], 2040, base, 0x18, c1, false);
        let p2 = build_ipv4_tcp([192, 168, 0, 125], 55123, [192, 168, 0, 50], 2040, base + c1.len() as u32, 0x18, c2, true);
        let p3 = build_ipv4_tcp([192, 168, 0, 125], 55123, [192, 168, 0, 50], 2040, base + (c1.len() + c2.len()) as u32, 0x18, c3, false);
        let fin = build_ipv4_tcp([192, 168, 0, 125], 55123, [192, 168, 0, 50], 2040, base + stream.len() as u32, TCP_FIN, b"", false);

        let mut all = Vec::new();
        for pkt in [&syn, &p2, &p1, &p2, &p3, &fin] {
            all.extend(reasm.feed_raw_packet(pkt, now));
        }

        assert_eq!(all.len(), 1);
        assert_eq!(all[0].direction, "IN");
        assert_eq!(all[0].peer_ip, "192.168.0.125");
        assert_eq!(all[0].sender_nick, "5진료실");
        assert_eq!(all[0].body_text, "1234test테스트");
        assert_eq!(reasm.active_flow_count(), 0);
    }
}
