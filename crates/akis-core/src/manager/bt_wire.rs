//! BitTorrent eş protokolü (BEP 3): el sıkışma ve ileti kodlama; uzantı protokolü (BEP 10),
//! üst veri değişimi (BEP 9 `ut_metadata`) ve eş değişimi (BEP 11 `ut_pex`) iletileri.

use std::collections::BTreeMap;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};

use tokio::io::{AsyncRead, AsyncReadExt};

use super::bencode::{BValue, decode_bencode_prefix, encode_bencode};
use super::bt_tracker::{parse_compact_v4, parse_compact_v6};
use super::bt_v2::{Hash, HashReq};

pub const PROTOCOL: &[u8; 19] = b"BitTorrent protocol";
/// İstenen blok boyu (BEP 3 önerisi).
pub const BLOCK_LEN: u32 = 16 * 1024;
/// Eşin isteyebileceği en büyük blok; üstü reddedilir.
pub const MAX_REQUEST_LEN: u32 = 128 * 1024;
/// Üst veri parçası boyu (BEP 9).
pub const METADATA_PIECE: usize = 16 * 1024;
/// Uzantı iletisi ve bitfield dışındaki iletiler için üst sınır.
const MAX_SMALL_MSG: usize = 1024 * 1024;

/// Bizim uzantı numaralarımız (eş bize bu numaralarla gönderir).
pub const EXT_HANDSHAKE: u8 = 0;
pub const OUR_UT_METADATA: u8 = 3;
pub const OUR_UT_PEX: u8 = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Handshake {
    pub reserved: [u8; 8],
    pub info_hash: [u8; 20],
    pub peer_id: [u8; 20],
}

impl Handshake {
    pub fn new(info_hash: [u8; 20], peer_id: [u8; 20]) -> Self {
        let mut reserved = [0u8; 8];
        // BEP 10 uzantı protokolü.
        reserved[5] |= 0x10;
        Self {
            reserved,
            info_hash,
            peer_id,
        }
    }

    /// BEP 52: v2 konuştuğumuzu bildirir.
    pub fn v2(mut self, yes: bool) -> Self {
        if yes {
            self.reserved[7] |= 0x10;
        }
        self
    }

    pub fn encode(&self) -> [u8; 68] {
        let mut out = [0u8; 68];
        out[0] = 19;
        out[1..20].copy_from_slice(PROTOCOL);
        out[20..28].copy_from_slice(&self.reserved);
        out[28..48].copy_from_slice(&self.info_hash);
        out[48..68].copy_from_slice(&self.peer_id);
        out
    }

    pub fn decode(raw: &[u8; 68]) -> Result<Self, String> {
        if raw[0] != 19 || &raw[1..20] != PROTOCOL {
            return Err("Eş BitTorrent protokolü konuşmuyor.".into());
        }
        let mut h = Self {
            reserved: [0; 8],
            info_hash: [0; 20],
            peer_id: [0; 20],
        };
        h.reserved.copy_from_slice(&raw[20..28]);
        h.info_hash.copy_from_slice(&raw[28..48]);
        h.peer_id.copy_from_slice(&raw[48..68]);
        Ok(h)
    }

    pub fn supports_extensions(&self) -> bool {
        self.reserved[5] & 0x10 != 0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Message {
    KeepAlive,
    Choke,
    Unchoke,
    Interested,
    NotInterested,
    Have(u32),
    Bitfield(Vec<u8>),
    Request {
        index: u32,
        begin: u32,
        length: u32,
    },
    Piece {
        index: u32,
        begin: u32,
        data: Vec<u8>,
    },
    Cancel {
        index: u32,
        begin: u32,
        length: u32,
    },
    Port(u16),
    Extended {
        id: u8,
        payload: Vec<u8>,
    },
    /// BEP 52: parça katmanı özetleri isteği, yanıtı ve reddi.
    HashRequest(HashReq),
    Hashes(HashReq, Vec<Hash>),
    HashReject(HashReq),
    /// Bilmediğimiz ileti (yok sayılır).
    Unknown(u8),
}

impl Message {
    pub fn encode(&self, out: &mut Vec<u8>) {
        let triple = |out: &mut Vec<u8>, id: u8, a: u32, b: u32, c: u32| {
            out.extend_from_slice(&13u32.to_be_bytes());
            out.push(id);
            out.extend_from_slice(&a.to_be_bytes());
            out.extend_from_slice(&b.to_be_bytes());
            out.extend_from_slice(&c.to_be_bytes());
        };
        let hashes = |out: &mut Vec<u8>, id: u8, r: &HashReq, list: &[Hash]| {
            out.extend_from_slice(&(49 + 32 * list.len() as u32).to_be_bytes());
            out.push(id);
            out.extend_from_slice(&r.root);
            for n in [r.base, r.index, r.length, r.proof] {
                out.extend_from_slice(&n.to_be_bytes());
            }
            for h in list {
                out.extend_from_slice(h);
            }
        };
        match self {
            Self::KeepAlive => out.extend_from_slice(&0u32.to_be_bytes()),
            Self::Choke => out.extend_from_slice(&[0, 0, 0, 1, 0]),
            Self::Unchoke => out.extend_from_slice(&[0, 0, 0, 1, 1]),
            Self::Interested => out.extend_from_slice(&[0, 0, 0, 1, 2]),
            Self::NotInterested => out.extend_from_slice(&[0, 0, 0, 1, 3]),
            Self::Have(i) => {
                out.extend_from_slice(&5u32.to_be_bytes());
                out.push(4);
                out.extend_from_slice(&i.to_be_bytes());
            }
            Self::Bitfield(b) => {
                out.extend_from_slice(&(1 + b.len() as u32).to_be_bytes());
                out.push(5);
                out.extend_from_slice(b);
            }
            Self::Request {
                index,
                begin,
                length,
            } => triple(out, 6, *index, *begin, *length),
            Self::Piece { index, begin, data } => {
                out.extend_from_slice(&(9 + data.len() as u32).to_be_bytes());
                out.push(7);
                out.extend_from_slice(&index.to_be_bytes());
                out.extend_from_slice(&begin.to_be_bytes());
                out.extend_from_slice(data);
            }
            Self::Cancel {
                index,
                begin,
                length,
            } => triple(out, 8, *index, *begin, *length),
            Self::Port(p) => {
                out.extend_from_slice(&3u32.to_be_bytes());
                out.push(9);
                out.extend_from_slice(&p.to_be_bytes());
            }
            Self::Extended { id, payload } => {
                out.extend_from_slice(&(2 + payload.len() as u32).to_be_bytes());
                out.push(20);
                out.push(*id);
                out.extend_from_slice(payload);
            }
            Self::HashRequest(r) => hashes(out, 21, r, &[]),
            Self::Hashes(r, list) => hashes(out, 22, r, list),
            Self::HashReject(r) => hashes(out, 23, r, &[]),
            Self::Unknown(_) => {}
        }
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut v = Vec::new();
        self.encode(&mut v);
        v
    }

    fn decode(id: u8, body: Vec<u8>) -> Result<Self, String> {
        let u32_at = |b: &[u8], i: usize| u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
        let need = |n: usize| {
            if body.len() == n {
                Ok(())
            } else {
                Err(format!("Eş iletisi bozuk (tür {id}, {} bayt).", body.len()))
            }
        };
        Ok(match id {
            0 => {
                need(0)?;
                Self::Choke
            }
            1 => {
                need(0)?;
                Self::Unchoke
            }
            2 => {
                need(0)?;
                Self::Interested
            }
            3 => {
                need(0)?;
                Self::NotInterested
            }
            4 => {
                need(4)?;
                Self::Have(u32_at(&body, 0))
            }
            5 => Self::Bitfield(body),
            6 | 8 => {
                need(12)?;
                let (index, begin, length) = (u32_at(&body, 0), u32_at(&body, 4), u32_at(&body, 8));
                if id == 6 {
                    Self::Request {
                        index,
                        begin,
                        length,
                    }
                } else {
                    Self::Cancel {
                        index,
                        begin,
                        length,
                    }
                }
            }
            7 => {
                if body.len() < 8 {
                    return Err("Eşin gönderdiği parça iletisi bozuk.".into());
                }
                let (index, begin) = (u32_at(&body, 0), u32_at(&body, 4));
                let mut data = body;
                data.drain(..8);
                Self::Piece { index, begin, data }
            }
            9 => {
                need(2)?;
                Self::Port(u16::from_be_bytes([body[0], body[1]]))
            }
            20 => {
                if body.is_empty() {
                    return Err("Eşin uzantı iletisi boş.".into());
                }
                let mut payload = body;
                let ext = payload.remove(0);
                Self::Extended { id: ext, payload }
            }
            21..=23 => {
                let bad = || format!("Eşin özet iletisi bozuk ({} bayt).", body.len());
                let (root, rest) = body.split_first_chunk::<32>().ok_or_else(bad)?;
                let (list, extra) = rest.get(16..).ok_or_else(bad)?.as_chunks::<32>();
                if !extra.is_empty() || (id != 22 && !list.is_empty()) {
                    return Err(bad());
                }
                let r = HashReq {
                    root: *root,
                    base: u32_at(rest, 0),
                    index: u32_at(rest, 4),
                    length: u32_at(rest, 8),
                    proof: u32_at(rest, 12),
                };
                match id {
                    21 => Self::HashRequest(r),
                    22 => Self::Hashes(r, list.to_vec()),
                    _ => Self::HashReject(r),
                }
            }
            other => Self::Unknown(other),
        })
    }
}

/// Bir ileti okur. `max_bitfield` parça sayısına göre bitfield üst sınırıdır; parça iletisi
/// en çok `MAX_REQUEST_LEN + 9` bayt olabilir.
pub async fn read_message<R: AsyncRead + Unpin>(
    r: &mut R,
    max_bitfield: usize,
) -> io::Result<Message> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len).await?;
    let len = u32::from_be_bytes(len) as usize;
    if len == 0 {
        return Ok(Message::KeepAlive);
    }
    let mut id = [0u8; 1];
    r.read_exact(&mut id).await?;
    let limit = match id[0] {
        5 => max_bitfield.max(1) + 1,
        7 => MAX_REQUEST_LEN as usize + 9,
        _ => MAX_SMALL_MSG,
    };
    if len > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Eş çok büyük ileti gönderdi ({len} bayt)."),
        ));
    }
    let mut body = vec![0u8; len - 1];
    r.read_exact(&mut body).await?;
    Message::decode(id[0], body).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// Bit haritası yardımcıları (en anlamlı bit ilk parça).
pub fn bitfield_from_bools(have: &[bool]) -> Vec<u8> {
    let mut out = vec![0u8; have.len().div_ceil(8)];
    for (i, h) in have.iter().enumerate() {
        if *h {
            out[i / 8] |= 0x80 >> (i % 8);
        }
    }
    out
}

pub fn bitfield_get(bits: &[u8], i: usize) -> bool {
    bits.get(i / 8).is_some_and(|b| b & (0x80 >> (i % 8)) != 0)
}

/// Bitfield parça sayısıyla uyumlu mu: uzunluk tam olmalı, fazladan bitler sıfır olmalı.
pub fn bitfield_valid(bits: &[u8], pieces: usize) -> bool {
    if bits.len() != pieces.div_ceil(8) {
        return false;
    }
    let spare = bits.len() * 8 - pieces;
    spare == 0 || bits.last().is_some_and(|b| b & ((1u8 << spare) - 1) == 0)
}

// ---------------------------------------------------------------------------
// Uzantı protokolü (BEP 10)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExtHandshake {
    /// Eşin bize gönderirken kullanacağımız `ut_metadata` numarası.
    pub ut_metadata: Option<u8>,
    pub ut_pex: Option<u8>,
    pub metadata_size: Option<usize>,
    pub client: Option<String>,
    pub listen_port: Option<u16>,
    pub reqq: Option<u32>,
}

impl ExtHandshake {
    pub fn encode(metadata_size: Option<usize>, listen_port: Option<u16>, client: &str) -> Vec<u8> {
        let mut m = BTreeMap::new();
        m.insert(
            b"ut_metadata".to_vec(),
            BValue::Int(i64::from(OUR_UT_METADATA)),
        );
        m.insert(b"ut_pex".to_vec(), BValue::Int(i64::from(OUR_UT_PEX)));
        let mut d = BTreeMap::new();
        d.insert(b"m".to_vec(), BValue::Dict(m));
        if let Some(sz) = metadata_size {
            d.insert(b"metadata_size".to_vec(), BValue::Int(sz as i64));
        }
        if let Some(p) = listen_port {
            d.insert(b"p".to_vec(), BValue::Int(i64::from(p)));
        }
        d.insert(b"reqq".to_vec(), BValue::Int(250));
        d.insert(b"v".to_vec(), BValue::Bytes(client.as_bytes().to_vec()));
        encode_bencode(&BValue::Dict(d))
    }

    pub fn decode(payload: &[u8]) -> Result<Self, String> {
        let (v, _) = decode_bencode_prefix(payload)?;
        if v.as_dict().is_none() {
            return Err("Uzantı el sıkışması sözlük değil.".into());
        }
        let ext_id = |name: &str| {
            v.get("m")
                .and_then(|m| m.get(name))
                .and_then(BValue::as_i64)
                .and_then(|n| u8::try_from(n).ok())
                .filter(|n| *n != 0)
        };
        Ok(Self {
            ut_metadata: ext_id("ut_metadata"),
            ut_pex: ext_id("ut_pex"),
            metadata_size: v
                .get("metadata_size")
                .and_then(BValue::as_i64)
                .and_then(|n| usize::try_from(n).ok())
                .filter(|n| *n > 0),
            client: v
                .get("v")
                .and_then(BValue::as_str)
                .map(|s| clean_client(&s)),
            listen_port: v
                .get("p")
                .and_then(BValue::as_i64)
                .and_then(|n| u16::try_from(n).ok())
                .filter(|n| *n != 0),
            reqq: v
                .get("reqq")
                .and_then(BValue::as_i64)
                .and_then(|n| u32::try_from(n).ok()),
        })
    }
}

/// Eşin istemci adını ekranda gösterilebilir yapar (denetim karakteri yok, en çok 40 karakter).
pub fn clean_client(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control())
        .take(40)
        .collect::<String>()
        .trim()
        .to_string()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MetadataMsg {
    Request {
        piece: usize,
    },
    Data {
        piece: usize,
        total_size: usize,
        data: Vec<u8>,
    },
    Reject {
        piece: usize,
    },
}

impl MetadataMsg {
    pub fn encode(&self) -> Vec<u8> {
        let mut d = BTreeMap::new();
        let (kind, piece) = match self {
            Self::Request { piece } => (0, *piece),
            Self::Data { piece, .. } => (1, *piece),
            Self::Reject { piece } => (2, *piece),
        };
        d.insert(b"msg_type".to_vec(), BValue::Int(kind));
        d.insert(b"piece".to_vec(), BValue::Int(piece as i64));
        if let Self::Data { total_size, .. } = self {
            d.insert(b"total_size".to_vec(), BValue::Int(*total_size as i64));
        }
        let mut out = encode_bencode(&BValue::Dict(d));
        if let Self::Data { data, .. } = self {
            out.extend_from_slice(data);
        }
        out
    }

    pub fn decode(payload: &[u8]) -> Result<Self, String> {
        let (v, used) = decode_bencode_prefix(payload)?;
        let int = |k: &str| {
            v.get(k)
                .and_then(BValue::as_i64)
                .and_then(|n| usize::try_from(n).ok())
        };
        let piece = int("piece").ok_or("Üst veri iletisinde parça numarası yok.")?;
        match int("msg_type") {
            Some(0) => Ok(Self::Request { piece }),
            Some(1) => Ok(Self::Data {
                piece,
                total_size: int("total_size").unwrap_or(0),
                data: payload[used..].to_vec(),
            }),
            Some(2) => Ok(Self::Reject { piece }),
            _ => Err("Üst veri iletisinin türü bilinmiyor.".into()),
        }
    }
}

/// BEP 11 eş değişimi: yalnızca eklenen eşler okunur (IPv4 ve IPv6).
pub fn parse_pex(payload: &[u8]) -> Vec<SocketAddr> {
    let Ok((v, _)) = decode_bencode_prefix(payload) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if let Some(raw) = v.get("added").and_then(BValue::as_bytes) {
        out.extend(parse_compact_v4(raw));
    }
    if let Some(raw) = v.get("added6").and_then(BValue::as_bytes) {
        out.extend(parse_compact_v6(raw));
    }
    out.truncate(200);
    out
}

/// BEP 11 iletisi: yalnızca IPv4 eşleri bildirir.
pub fn encode_pex(added: &[SocketAddr]) -> Vec<u8> {
    let mut raw = Vec::new();
    for a in added.iter().take(50) {
        if let SocketAddr::V4(v4) = a {
            raw.extend_from_slice(&v4.ip().octets());
            raw.extend_from_slice(&v4.port().to_be_bytes());
        }
    }
    let mut d = BTreeMap::new();
    d.insert(b"added".to_vec(), BValue::Bytes(raw));
    d.insert(b"added.f".to_vec(), BValue::Bytes(Vec::new()));
    d.insert(b"dropped".to_vec(), BValue::Bytes(Vec::new()));
    encode_bencode(&BValue::Dict(d))
}

/// Peer id'deki Azureus tarzı istemci kodunu kısa ada çevirir (`-qB4650-` → "qB 4.6.5").
pub fn client_from_peer_id(id: &[u8; 20]) -> String {
    if id[0] == b'-' && id[7] == b'-' && id[1..7].iter().all(u8::is_ascii_alphanumeric) {
        let code = String::from_utf8_lossy(&id[1..3]).into_owned();
        let name = match code.as_str() {
            "qB" => "qBittorrent",
            "TR" => "Transmission",
            "UT" => "µTorrent",
            "LT" => "libtorrent",
            "lt" => "rTorrent",
            "DE" => "Deluge",
            "AZ" => "Vuze",
            "BC" => "BitComet",
            "AK" => "Akış",
            "BI" => "BiglyBT",
            "WW" => "WebTorrent",
            "XL" => "Xunlei",
            _ => return clean_client(&String::from_utf8_lossy(&id[1..7])),
        };
        return name.to_string();
    }
    "—".to_string()
}

/// Test ve günlük için: yerel bir adres mi.
pub fn is_loopback(addr: &SocketAddr) -> bool {
    match addr.ip() {
        IpAddr::V4(v4) => v4.is_loopback() || v4 == Ipv4Addr::UNSPECIFIED,
        IpAddr::V6(v6) => v6.is_loopback(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn messages_round_trip_and_limits() {
        let msgs = vec![
            Message::KeepAlive,
            Message::Choke,
            Message::Unchoke,
            Message::Interested,
            Message::NotInterested,
            Message::Have(7),
            Message::Bitfield(vec![0b1010_0000]),
            Message::Request {
                index: 1,
                begin: 16384,
                length: 16384,
            },
            Message::Piece {
                index: 2,
                begin: 0,
                data: vec![9; 100],
            },
            Message::Cancel {
                index: 1,
                begin: 0,
                length: 16384,
            },
            Message::Port(6881),
            Message::Extended {
                id: 0,
                payload: b"de".to_vec(),
            },
        ];
        let mut buf = Vec::new();
        for m in &msgs {
            m.encode(&mut buf);
        }
        let mut r = buf.as_slice();
        for m in &msgs {
            assert_eq!(&read_message(&mut r, 1).await.unwrap(), m);
        }
        // BEP 52 özet iletileri: başlık 48 bayt, `hashes`'te 32'şer baytlık özetler.
        let r = HashReq {
            root: [7; 32],
            base: 1,
            index: 512,
            length: 512,
            proof: 9,
        };
        for (m, id, len) in [
            (Message::HashRequest(r), 21, 49),
            (Message::Hashes(r, vec![[1; 32], [2; 32]]), 22, 49 + 64),
            (Message::HashReject(r), 23, 49),
        ] {
            let b = m.to_bytes();
            assert_eq!((b[3], b[4], b.len()), (len, id, len as usize + 4));
            assert_eq!(b[37..53], [0, 0, 0, 1, 0, 0, 2, 0, 0, 0, 2, 0, 0, 0, 0, 9]);
            assert_eq!(read_message(&mut b.as_slice(), 1).await.unwrap(), m);
        }
        let cut = [&[0, 0, 0, 40, 21][..], &[0; 39]].concat();
        assert!(read_message(&mut cut.as_slice(), 1).await.is_err());
        // Dev ileti reddedilir.
        let mut big = (5_000_000u32).to_be_bytes().to_vec();
        big.push(7);
        assert!(read_message(&mut big.as_slice(), 1).await.is_err());
        // Bitfield sınırı parça sayısına göre.
        let bf = Message::Bitfield(vec![0; 10]).to_bytes();
        assert!(read_message(&mut bf.as_slice(), 2).await.is_err());

        let hs = Handshake::new([1; 20], [2; 20]);
        let back = Handshake::decode(&hs.encode()).unwrap();
        assert!(back.supports_extensions());
        assert_eq!(back, hs);
    }

    #[test]
    fn bitfield_and_extensions() {
        let have = [true, false, true, true, false, false, false, false, true];
        let bf = bitfield_from_bools(&have);
        assert_eq!(bf, vec![0b1011_0000, 0b1000_0000]);
        assert!(bitfield_valid(&bf, 9));
        assert!(!bitfield_valid(&bf, 8));
        assert!(!bitfield_valid(&[0xFF, 0xFF], 9), "fazladan bit açık");
        assert!(bitfield_get(&bf, 8) && !bitfield_get(&bf, 1) && !bitfield_get(&bf, 99));

        let eh = ExtHandshake::encode(Some(1234), Some(6881), "Akis/0");
        let back = ExtHandshake::decode(&eh).unwrap();
        assert_eq!(back.ut_metadata, Some(OUR_UT_METADATA));
        assert_eq!(back.ut_pex, Some(OUR_UT_PEX));
        assert_eq!(back.metadata_size, Some(1234));
        assert_eq!(back.client.as_deref(), Some("Akis/0"));
        assert_eq!(back.listen_port, Some(6881));

        let data = MetadataMsg::Data {
            piece: 1,
            total_size: 20000,
            data: vec![b'x'; 3616],
        };
        assert_eq!(MetadataMsg::decode(&data.encode()).unwrap(), data);
        let req = MetadataMsg::Request { piece: 0 };
        assert_eq!(MetadataMsg::decode(&req.encode()).unwrap(), req);

        let pex = encode_pex(&["1.2.3.4:5".parse().unwrap()]);
        assert_eq!(parse_pex(&pex), vec!["1.2.3.4:5".parse().unwrap()]);

        let mut id = [b'0'; 20];
        id[..8].copy_from_slice(b"-qB4650-");
        assert_eq!(client_from_peer_id(&id), "qBittorrent");
        assert_eq!(clean_client("a\u{7}b"), "ab");
    }
}
