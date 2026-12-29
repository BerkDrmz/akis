//! Saf segment planlayıcı. Ağ ve diskten habersizdir; `docs/ENGINE.md` kurallarını uygular.
//!
//! Her bayt şu kümelerden tam olarak birindedir: tamam, bir segmentte (henüz alınmamış),
//! atanmamış. Segmentler her zaman sınırlı `[start, end)` aralığıdır.

use serde::{Deserialize, Serialize};

/// Planlayıcı ayarları.
#[derive(Debug, Clone, Copy)]
pub struct PlanConfig {
    /// Hizalama (bayt). Kesim noktaları bunun katıdır.
    pub align: u64,
    /// Bir segmentin bölünebilmesi için kalan en küçük boyut.
    pub min_split: u64,
    /// Kesim noktasının, sahibin konumundan en az bu kadar ileride olması (yolda olan veri).
    pub guard: u64,
    /// Hız biliniyorsa koruma payı en az `hız × guard_secs` olur (RTT + soket arabellekleri).
    pub guard_secs: f64,
    /// Kalan süresi bundan kısa segment bölünmez. Çalan işçinin bağlantısı açıktır
    /// (keep-alive), yeni istek bir gidiş-dönüş tutar; bu yüzden eşik kısadır.
    pub min_steal_eta: f64,
    /// Çalmada iki parçanın her birinin en küçük boyutu. Sondaki yavaş bağlantıların 1–2 MB'lık
    /// kalanları da paylaşılabilsin diye `min_split`ten küçüktür.
    pub steal_min: u64,
    /// Yeni isteğin ilk baytına kadar geçen süre. Kesim payı buna göre: çalan bu kadar geç başlar.
    pub delay_secs: f64,
    /// Sıralı indirme (B07): bağlantılar dosyayı baştan sona `chunk` büyüklüğünde ardışık
    /// parçalarla alır; baştaki kesintisiz kısım hızla büyür, oynatıcıya verilebilir.
    pub sequential: bool,
    pub chunk: u64,
}

impl Default for PlanConfig {
    fn default() -> Self {
        Self {
            align: 4096,
            min_split: 1 << 20,
            guard: 32 << 10,
            guard_secs: 0.1,
            min_steal_eta: 0.3,
            steal_min: 32 << 10,
            delay_secs: 0.0,
            sequential: false,
            chunk: 4 << 20,
        }
    }
}

pub type SegId = u64;

/// Bir bağlantıya verilen iş: `[start, end)` aralığını iste.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Assignment {
    pub seg: SegId,
    pub start: u64,
    pub end: u64,
}

/// Gelen veri parçası için karar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Accept {
    /// Diske yazılacak konum.
    pub offset: u64,
    /// Yazılacak bayt sayısı (segment sınırına kırpılmış).
    pub len: u64,
    /// Segment bitti (veya kısaltıldı ve sona ulaşıldı); bağlantı bu yanıtı bırakmalı.
    pub stop: bool,
}

/// Etkin bir segmentin anlık durumu (C01 bağlantı haritası ve tablosu).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SegView {
    pub id: SegId,
    pub start: u64,
    pub pos: u64,
    pub end: u64,
}

#[derive(Debug, Clone)]
struct Seg {
    id: SegId,
    start: u64,
    pos: u64,
    end: u64,
    /// Başka segmentten kesilerek oluştu.
    stolen: bool,
}

#[derive(Debug, Clone)]
pub struct Planner {
    size: u64,
    cfg: PlanConfig,
    segs: Vec<Seg>,
    /// Sıralı, kesişmeyen atanmamış aralıklar.
    free: Vec<(u64, u64)>,
    /// İşçi aldı ama konumlu yazma henüz bitmedi. Bu aralıklar ne
    /// sürdürülebilir ne de bütünlük hesabına katılabilir.
    writing: Vec<(u64, u64)>,
    done_bytes: u64,
    next_id: SegId,
    /// Bağlantı eklenirken ölçülmemiş parçalar için hız tahmini ([`Self::grow`]).
    guess: Option<f64>,
    /// Sunucunun bağlantı sınırı görüldü ([`Planner::cautious`]).
    wary: bool,
    /// Dosyanın başını getiren segmentin devamı: o bitince aynı bağlantı sürdürür. Böylece
    /// ilk bağlantının toplam payı da diğerlerininki kadar olur.
    follow: Option<(SegId, u64, u64)>,
    /// Sonu öne alınmış segmentler: sahibi yanıtı yarıda bırakır (HTTP/1.1'de bağlantı kapanır).
    cut: Vec<SegId>,
}

/// Çok hızlı bağlantının ezilmiş akıştan alacağı en küçük parça.
const FAST_PIECE: u64 = 8 << 10;

impl Planner {
    /// `done` daha önce tamamlanmış aralıklardır (devam etme). Sıralı ve kesişmez olmalıdır.
    pub fn new(size: u64, cfg: PlanConfig, done: &[(u64, u64)]) -> Self {
        let mut free = Vec::new();
        let mut cur = 0;
        let mut done_bytes = 0;
        for &(a, b) in done {
            let (a, b) = (a.min(size), b.min(size));
            if a > cur {
                free.push((cur, a));
            }
            done_bytes += b.saturating_sub(a.max(cur));
            cur = cur.max(b);
        }
        if cur < size {
            free.push((cur, size));
        }
        Self {
            size,
            cfg,
            segs: Vec::new(),
            free,
            writing: Vec::new(),
            done_bytes,
            next_id: 0,
            guess: None,
            wary: false,
            follow: None,
            cut: Vec::new(),
        }
    }

    pub fn size(&self) -> u64 {
        self.size
    }

    pub fn done_bytes(&self) -> u64 {
        self.done_bytes
    }

    pub fn is_complete(&self) -> bool {
        self.done_bytes == self.size
    }

    pub fn active_segments(&self) -> usize {
        self.segs.len()
    }

    /// Etkin segmentlerin anlık görünümü, başlangıç konumuna göre sıralı.
    pub fn segments(&self) -> Vec<SegView> {
        let mut out: Vec<SegView> = self
            .segs
            .iter()
            .map(|s| SegView {
                id: s.id,
                start: s.start,
                pos: s.pos,
                end: s.end,
            })
            .collect();
        out.sort_by_key(|s| (s.start, s.id));
        out
    }

    fn align_up(&self, v: u64) -> u64 {
        let a = self.cfg.align.max(1);
        v.div_ceil(a) * a
    }

    fn align_down(&self, v: u64) -> u64 {
        let a = self.cfg.align.max(1);
        v / a * a
    }

    fn new_seg(&mut self, start: u64, end: u64) -> Assignment {
        let id = self.next_id;
        self.next_id += 1;
        self.segs.push(Seg {
            id,
            start,
            pos: start,
            end,
            stolen: false,
        });
        Assignment {
            seg: id,
            start,
            end,
        }
    }

    /// İlk dağıtım: atanmamış alanı `conns` bağlantıya eşit ve hizalı böler.
    pub fn initial(&mut self, conns: usize) -> Vec<Assignment> {
        let total: u64 = self.free.iter().map(|(a, b)| b - a).sum();
        if total == 0 || conns == 0 {
            return Vec::new();
        }
        let wanted = (conns as u64).min(total.div_ceil(self.cfg.min_split).max(1));
        let share = if self.cfg.sequential {
            self.align_up(self.cfg.chunk.max(self.cfg.min_split))
        } else {
            self.align_up(total.div_ceil(wanted)).max(self.cfg.align)
        };
        let mut out = Vec::new();
        while out.len() < conns {
            let Some(&(a, b)) = self.free.first() else {
                break;
            };
            let end = if b - a > share + self.cfg.min_split / 2 {
                self.align_up(a + share).min(b)
            } else {
                b
            };
            if end >= b {
                self.free.remove(0);
            } else {
                self.free[0].0 = end;
            }
            out.push(self.new_seg(a, end));
        }
        out
    }

    /// Seyrek ve iri iş çalma: parçalar en az `min_split`, kalan süre en az 1,5 sn, koruma
    /// payı en az 256 KiB. Bağlantı sınırlı sunucuda her kesim bir yeniden bağlanmadır.
    pub fn cautious(&mut self) {
        self.wary = true;
        self.cfg.steal_min = self.cfg.steal_min.max(self.cfg.min_split);
        self.cfg.min_steal_eta = self.cfg.min_steal_eta.max(1.5);
        self.cfg.guard = self.cfg.guard.max(256 << 10);
    }

    /// Otomatik kip tek bağlantıya döndü. Yeni işçi beklenmezken her
    /// bitişik boşluğu bir istekte al. Mevcut atamalara ve yazılara dokunma.
    pub(crate) fn finish_contiguous(&mut self) {
        self.cfg.sequential = false;
    }

    /// İndirme sürerken bağlantı eklenecek. Yeni bağlantı işini sürenlerden böler; hızı henüz
    /// ölçülmemiş parçalar da `rate` (bağlantı başına tahmin, bayt/sn) ile bölünebilir. Kesim
    /// yeni bağlantının gecikmesini saydığı için geç açılan da ötekilerle birlikte biter.
    pub fn grow(&mut self, rate: f64) {
        if rate > 0.0 {
            self.guess = Some(rate);
        }
    }

    /// Yolda kayıp bütün bağlantıları bodur bıraktı ([`Self::grow`]'dan sonra). Taze bağlantı,
    /// ağır akanın elindeki küçük parçayı da böler; kalan süre eşiği değişmez. Bağlantı sınırlı
    /// sunucuda ([`Self::cautious`]) iş çalma seyrek kalır.
    pub(crate) fn relieve(&mut self, rate: f64) {
        self.grow(rate);
        if !self.wary {
            self.cfg.steal_min = self.cfg.steal_min.min(64 << 10);
        }
    }

    /// Dosyanın başı `[0, n)` zaten gelen bir yanıttan okunacaksa o kısmı segment yapar
    /// (yalnızca baştan başlayan, atanmamış bir boşluk varsa). `conns` bağlantıya düşen eşit pay
    /// `n`'den belirgin büyükse payın kalanı bu segmentin devamı olarak ayrılır; o zaman geri
    /// kalan alan `conns - 1` bağlantınındır ([`Self::has_follow`]).
    pub fn reserve_head(&mut self, n: u64, conns: usize) -> Option<Assignment> {
        let total: u64 = self.free.iter().map(|(a, b)| b - a).sum();
        let &(a, b) = self.free.first()?;
        if a != 0 || n == 0 {
            return None;
        }
        let share = self.align_up(total.div_ceil(conns.max(1) as u64)).min(b);
        if !self.cfg.sequential && share >= n + self.cfg.min_split {
            if share >= b {
                self.free.remove(0);
            } else {
                self.free[0].0 = share;
            }
            let head = self.new_seg(0, n);
            self.follow = Some((head.seg, n, share));
            return Some(head);
        }
        let end = n.min(b);
        if end >= b {
            self.free.remove(0);
        } else {
            self.free[0].0 = end;
        }
        Some(self.new_seg(0, end))
    }

    /// Dosyanın başını getiren yanıtın payı: `conns` bağlantıya düşen eşit pay, en az `min`.
    /// Sıralı kipte yalnızca `min`; sonraki parçalar sırayla dağıtılır.
    pub fn head_share(&self, min: u64, conns: usize) -> u64 {
        if self.cfg.sequential {
            return min;
        }
        let total: u64 = self.free.iter().map(|(a, b)| b - a).sum();
        self.align_up(total.div_ceil(conns.max(1) as u64)).max(min)
    }

    /// Atanmamış alan tam `at`'te başlıyorsa oradan bir parça (en çok `end`'e kadar): açık duran
    /// yanıt yeni istek açmadan sürer.
    pub fn take_at(&mut self, at: u64, end: u64) -> Option<Assignment> {
        let i = self.free.iter().position(|&(a, _)| a == at)?;
        let (a, b) = self.free[i];
        let mut to = b.min(end);
        if self.cfg.sequential {
            to = to.min(self.align_up(a + self.cfg.chunk.max(self.cfg.min_split)));
        }
        if to <= a {
            return None;
        }
        if to >= b {
            self.free.remove(i);
        } else {
            self.free[i].0 = to;
        }
        Some(self.new_seg(a, to))
    }

    /// `at`'te başlayan segmentin yanıtı henüz gelmediyse işi açık duran ilk yanıta geçer: veri
    /// zaten o bağlantıdan akıyor, yeni yanıtı beklemek boşa süredir. Eski sahibi segmentini
    /// bulamayınca başka işe bakar.
    pub(crate) fn take_unstarted(&mut self, at: u64, end: u64) -> Option<Assignment> {
        let i = self
            .segs
            .iter()
            .position(|s| s.start == at && s.pos == at && s.end <= end)?;
        let s = self.segs.remove(i);
        Some(self.new_seg(at, s.end))
    }

    /// Başka atanmamış iş kalmadıysa en çok `max` baytı kalan etkin segmentler: `(seg, konum,
    /// bitiş)`. Susan kuyruğu boştaki bağlantı ikinci kez isteyebilir (bkz. [`Self::rescue`]).
    pub(crate) fn tails(&self, max: u64) -> Vec<(SegId, u64, u64)> {
        if !self.free.is_empty() || self.follow.is_some() {
            return Vec::new();
        }
        self.segs
            .iter()
            .filter(|s| s.pos < s.end && s.end - s.pos <= max)
            .map(|s| (s.id, s.pos, s.end))
            .collect()
    }

    /// Susan `seg`'in sahibi `keep` bayt daha tutar, kalanı ayrı bir segment olur.
    pub(crate) fn split_after(&mut self, seg: SegId, keep: u64) -> Option<Assignment> {
        let align = self.cfg.align.max(1);
        let s = self.segs.iter_mut().find(|s| s.id == seg)?;
        let cut = (s.pos + keep).div_ceil(align) * align;
        if cut >= s.end {
            return None;
        }
        let end = std::mem::replace(&mut s.end, cut);
        self.cut.push(seg);
        Some(self.new_seg(cut, end))
    }

    /// `seg`'in kuyruğu başka bağlantıdan eksiksiz geldi: hâlâ alınmamış kısmı yazılmak üzere
    /// ayırır ve segmenti kapatır. Sahibi sonraki baytlarında segmentini bulamaz ve durur.
    /// Bu arada bölündüyse ya da bittiyse `None`; yazılmış baytlara dokunulmaz.
    pub(crate) fn rescue(&mut self, seg: SegId, end: u64) -> Option<Accept> {
        let s = self.segs.iter().find(|s| s.id == seg && s.end == end)?;
        let len = s.end - s.pos;
        self.cut.push(seg);
        Some(self.begin_write(seg, len))
    }

    /// Dosya başının devamı ilk bağlantıya ayrıldı mı.
    pub fn has_follow(&self) -> bool {
        self.follow.is_some()
    }

    /// Ayrılan devam, `seg` bittiyse (ya da `None`: başka iş kalmadıysa) atanmamışa döner.
    fn release_follow(&mut self, seg: Option<SegId>) {
        if let Some((id, a, b)) = self.follow
            && seg.is_none_or(|s| s == id)
        {
            self.follow = None;
            self.release(a, b);
        }
    }

    /// Boşalan bağlantı için iş: önce atanmamış alan, yoksa en uzun sürecek segmenti böl.
    /// `rate(seg)` o segmentin ölçülen hızıdır (bayt/sn). 0 = henüz ölçülmedi: hiç hız
    /// bilinmiyorsa bölünmez; biliniyorsa, sonda çalınmış ve yanıtı yolda olan parça ortalama
    /// hızla ve ilk yanıt süresi eklenerek değerlendirilir (aynı anda boşalan birkaç bağlantı
    /// aynı kuyruğu paylaşabilsin).
    pub fn next(&mut self, rate: impl Fn(SegId) -> f64) -> Option<Assignment> {
        self.next_with(self.cfg, 0.0, rate)
    }

    /// Bağlantısı açık işçiye iş: isteğin yanıtı kurulumsuz, tek gidiş dönüşte (`rtt` sn) gelir.
    /// Kalan süre eşiği ilk bağlantının süresine göre tutulursa uzak sunucuda son saniyelerde
    /// boşa çıkan bağlantılar bekler ve dosyayı en yavaşı bitirir.
    ///
    /// `own`: bu bağlantının son işteki hızı (bilinmiyorsa 0). Ötekilerden çok hızlıysa onların
    /// bekleyeceği küçük parçalar da bölünür; yoksa dosyayı saniyelerce en ağırı bitirir.
    pub fn next_open(
        &mut self,
        rtt: f64,
        own: f64,
        rate: impl Fn(SegId) -> f64,
    ) -> Option<Assignment> {
        let mut cfg = self.cfg;
        // Bağlantı sınırlı sunucuda ([`Self::cautious`]) iş çalma seyrek kalır; kapatıldıysa hiç
        // yapılmaz.
        if self.wary || cfg.min_steal_eta.is_infinite() {
            return self.next_with(cfg, 0.0, rate);
        }
        cfg.min_steal_eta = cfg.min_steal_eta.min((4.0 * rtt).max(0.3));
        cfg.guard_secs = cfg.guard_secs.min(rtt.max(0.1));
        cfg.delay_secs = cfg.delay_secs.min(1.25 * rtt);
        cfg.steal_min = cfg.steal_min.min(64 << 10);
        self.next_with(cfg, own, rate)
    }

    /// `seg` bitti; sonu daha önce öne alınmış mıydı?
    pub(crate) fn was_cut(&mut self, seg: SegId) -> bool {
        let n = self.cut.len();
        self.cut.retain(|s| *s != seg);
        self.cut.len() != n
    }

    fn next_with(
        &mut self,
        cfg: PlanConfig,
        own: f64,
        rate: impl Fn(SegId) -> f64,
    ) -> Option<Assignment> {
        if self.free.is_empty() {
            self.release_follow(None);
        }
        if let Some(&(a, b)) = self.free.first() {
            // Sıralı kipte en öndeki boşluktan bir parça; kalan sonra.
            let piece = if cfg.sequential {
                Some(cfg.chunk.max(cfg.min_split))
            } else {
                None
            };
            let end = match piece {
                Some(n) => {
                    let c = self.align_up(a + n);
                    if c + cfg.min_split / 2 < b { c } else { b }
                }
                None => b,
            };
            if end >= b {
                self.free.remove(0);
            } else {
                self.free[0].0 = end;
            }
            return Some(self.new_seg(a, end));
        }
        // İş çalma: kalan süresi en uzun segment.
        let min_piece = cfg.steal_min;
        let rates: Vec<f64> = self.segs.iter().map(|s| rate(s.id)).collect();
        let measured: Vec<f64> = rates.iter().copied().filter(|r| *r > 0.0).collect();
        // Çalanın hızı bilinmiyorsa diğer bağlantıların ortalaması varsayılır.
        let thief = own.max(match measured.len() {
            0 => self.guess.unwrap_or(0.0),
            n => measured.iter().sum::<f64>() / n as f64,
        });
        let mut best: Option<(usize, f64, u64, f64, f64, u64)> = None;
        for (i, s) in self.segs.iter().enumerate() {
            let remaining = s.end.saturating_sub(s.pos);
            let pending = rates[i] <= 0.0;
            let r = if pending { thief } else { rates[i] };
            if r <= 0.0 || (pending && !s.stolen && self.guess.is_none()) {
                continue;
            }
            let wait = if pending && s.pos == s.start {
                cfg.delay_secs
            } else {
                0.0
            };
            // Sahibi çalandan çok yavaş: parçanın küçüklüğü değil, bekletecek süre önemli.
            let (floor, min_piece) = if !pending && own >= r * 4.0 {
                (cfg.guard.min(FAST_PIECE), min_piece.min(FAST_PIECE))
            } else {
                (cfg.guard, min_piece)
            };
            let guard = floor.max((r * cfg.guard_secs) as u64);
            if remaining < guard + 2 * min_piece {
                continue;
            }
            let eta = wait + remaining as f64 / r;
            if eta < cfg.min_steal_eta {
                continue;
            }
            if best.is_none_or(|(_, k, ..)| eta > k) {
                best = Some((i, eta, guard, r, wait, min_piece));
            }
        }
        let (i, _, guard, owner, wait, min_piece) = best?;
        let (pos, end) = (self.segs[i].pos, self.segs[i].end);
        // Kesim, iki tarafın aynı anda bitmesi için: hızlarla orantılı (yavaş sahip az tutar) ve
        // çalan, isteğinin ilk baytı gelene kadar beklediği için sahibin payı o süre kadar fazla.
        let late = (cfg.delay_secs - wait).max(0.0);
        let keep = (((end - pos) as f64 + late * thief) * owner / (owner + thief)) as u64;
        let cut = self
            .align_up(pos + keep.max(guard))
            .min(self.align_down(end - min_piece));
        if cut < pos + guard || cut + min_piece > end {
            return None;
        }
        self.segs[i].end = cut;
        self.cut.push(self.segs[i].id);
        let a = self.new_seg(cut, end);
        if let Some(s) = self.segs.last_mut() {
            s.stolen = true;
        }
        Some(a)
    }

    /// `seg` için `len` bayt geldi. Segment sonunu aşan kısım yazılmaz (fazla indirme).
    pub fn accept(&mut self, seg: SegId, len: u64) -> Accept {
        let Some(s) = self.segs.iter_mut().find(|s| s.id == seg) else {
            return Accept {
                offset: 0,
                len: 0,
                stop: true,
            };
        };
        let take = len.min(s.end - s.pos);
        let offset = s.pos;
        s.pos += take;
        self.done_bytes += take;
        let stop = s.pos >= s.end;
        if stop {
            self.segs.retain(|x| x.id != seg);
            self.release_follow(Some(seg));
        }
        Accept {
            offset,
            len: take,
            stop,
        }
    }

    /// Yazma sırasında segment bölünebilir. Aralığı önce ayır, tamamlanmayı
    /// işçi kilit dışında diske yazdıktan sonra bildir.
    pub(crate) fn begin_write(&mut self, seg: SegId, len: u64) -> Accept {
        let a = self.accept(seg, len);
        if a.len != 0 {
            self.done_bytes -= a.len;
            self.writing.push((a.offset, a.offset + a.len));
        }
        a
    }

    pub(crate) fn finish_write(&mut self, a: Accept, ok: bool) {
        let end = a.offset + a.len;
        let i = self
            .writing
            .iter()
            .position(|&r| r == (a.offset, end))
            .expect("ayrılmış yazma aralığı");
        self.writing.swap_remove(i);
        if ok {
            self.done_bytes += a.len;
        } else {
            self.release(a.offset, end);
        }
    }

    /// Dosyanın sıfırdan başlayarak eksiksiz yazılmış bölümünün sonu.
    pub(crate) fn written_prefix(&self) -> u64 {
        self.free
            .first()
            .map(|r| r.0)
            .into_iter()
            .chain(self.follow.map(|(_, a, _)| a))
            .chain(self.segs.iter().map(|s| s.pos))
            .chain(self.writing.iter().map(|r| r.0))
            .min()
            .unwrap_or(self.size)
    }

    /// Segmentin henüz alınmamış bayt sayısı (segment bittiyse `None`).
    pub fn remaining(&self, seg: SegId) -> Option<u64> {
        self.segs
            .iter()
            .find(|s| s.id == seg)
            .map(|s| s.end.saturating_sub(s.pos))
    }

    /// Bağlantı koptu veya iptal edildi: alınmamış kısım atanmamışa döner.
    pub fn abort(&mut self, seg: SegId) {
        if let Some(i) = self.segs.iter().position(|s| s.id == seg) {
            let s = self.segs.remove(i);
            if s.pos < s.end {
                self.release(s.pos, s.end);
            }
            self.release_follow(Some(seg));
        }
    }

    /// Segment yanıtı erken bitti (sunucu daha az gönderdi): `abort` ile aynı.
    pub fn short(&mut self, seg: SegId) {
        self.abort(seg);
    }

    fn release(&mut self, a: u64, b: u64) {
        let i = self.free.partition_point(|&(x, _)| x < a);
        self.free.insert(i, (a, b));
        // Bitişik aralıkları birleştir.
        let mut merged: Vec<(u64, u64)> = Vec::with_capacity(self.free.len());
        for &(x, y) in &self.free {
            match merged.last_mut() {
                Some(last) if last.1 == x => last.1 = y,
                _ => merged.push((x, y)),
            }
        }
        self.free = merged;
    }

    /// Tamamlanan aralıklar (devam etme durumu için). `[0,size)` eksi atanmamış ve segmentlerin kalanı.
    pub fn done_ranges(&self) -> Vec<(u64, u64)> {
        let mut holes: Vec<(u64, u64)> = self.free.clone();
        holes.extend_from_slice(&self.writing);
        holes.extend(self.follow.map(|(_, a, b)| (a, b)));
        holes.extend(
            self.segs
                .iter()
                .filter(|s| s.pos < s.end)
                .map(|s| (s.pos, s.end)),
        );
        holes.sort_unstable();
        let mut out = Vec::new();
        let mut cur = 0;
        for (a, b) in holes {
            if a > cur {
                out.push((cur, a));
            }
            cur = cur.max(b);
        }
        if cur < self.size {
            out.push((cur, self.size));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const MB: u64 = 1 << 20;

    #[test]
    fn single_worker_finishes_large_contiguous_tail_without_repeating_requests() {
        let cfg = PlanConfig {
            sequential: true,
            chunk: 64 * MB,
            ..Default::default()
        };
        let mut p = Planner::new(1120 * MB, cfg, &[(0, 16 * MB), (68 * MB, 80 * MB)]);
        p.finish_contiguous();
        let gap = p.next(|_| 0.0).unwrap();
        assert_eq!((gap.start, gap.end), (16 * MB, 68 * MB));
        p.accept(gap.seg, gap.end - gap.start);
        let rest = p.next(|_| 0.0).unwrap();
        assert_eq!((rest.start, rest.end), (80 * MB, 1120 * MB));
        p.accept(rest.seg, rest.end - rest.start);
        assert!(p.is_complete());
    }

    #[test]
    fn sequential_hands_out_ordered_chunks() {
        let cfg = PlanConfig {
            sequential: true,
            ..Default::default()
        };
        let mut p = Planner::new(100 * MB, cfg, &[(0, MB)]);
        let a = p.initial(3);
        assert_eq!(
            a.iter().map(|x| (x.start, x.end)).collect::<Vec<_>>(),
            [(MB, 5 * MB), (5 * MB, 9 * MB), (9 * MB, 13 * MB)]
        );
        // İlki bitince sıradaki parça, dosyanın sonu değil.
        p.accept(a[0].seg, 4 * MB);
        let n = p.next(|_| 0.0).unwrap();
        assert_eq!((n.start, n.end), (13 * MB, 17 * MB));
        assert_eq!(p.done_ranges()[0], (0, 5 * MB));
        // Son parça küçük artığı da alır.
        let mut p = Planner::new(9 * MB + MB / 4, cfg, &[]);
        let a = p.initial(2);
        assert_eq!(a[1].end, 8 * MB);
        let n = p.next(|_| 0.0).unwrap();
        assert_eq!((n.start, n.end), (8 * MB, 9 * MB + MB / 4));
    }

    /// Sonradan eklenen bağlantılar sürenlerin işini böler; geç başladıkları hâlde hepsi birlikte
    /// biter. Hız henüz ölçülmediyse tahmin kullanılır.
    #[test]
    fn added_connections_split_running_ones_and_finish_together() {
        let cfg = PlanConfig {
            delay_secs: 0.15,
            ..Default::default()
        };
        let mut p = Planner::new(96 * MB, cfg, &[]);
        let first = p.initial(8);
        assert!(p.next(|_| 0.0).is_none());
        for a in &first {
            p.accept(a.seg, 64 << 10);
        }
        let rate = 2.0 * MB as f64;
        p.grow(rate);
        for _ in 0..8 {
            p.next(|_| 0.0).expect("bölünmeli");
        }
        let segs = p.segments();
        assert_eq!(segs.len(), 16);
        for w in segs.windows(2) {
            assert_eq!(w[0].end, w[1].start);
        }
        let ends: Vec<f64> = segs
            .iter()
            .map(|s| {
                let wait = if first.iter().any(|a| a.seg == s.id) {
                    0.0
                } else {
                    0.15
                };
                wait + (s.end - s.pos) as f64 / rate
            })
            .collect();
        let (lo, hi) = ends
            .iter()
            .fold((f64::MAX, 0.0f64), |(l, h), e| (l.min(*e), h.max(*e)));
        assert!(hi - lo < 0.02, "{lo} – {hi}");
    }

    #[test]
    fn out_of_order_and_failed_writes_never_advance_the_hash_or_resume_over_a_hole() {
        let mut p = Planner::new(2 * MB, PlanConfig::default(), &[]);
        let segs = p.initial(2);
        let first = p.begin_write(segs[0].seg, MB);
        let last = p.begin_write(segs[1].seg, MB);
        assert!(p.done_ranges().is_empty());
        p.finish_write(last, true);
        assert_eq!(p.written_prefix(), 0);
        assert_eq!(p.done_ranges(), vec![(MB, 2 * MB)]);
        assert!(!p.is_complete());
        p.finish_write(first, false);
        assert_eq!(p.written_prefix(), 0);
        assert_eq!(p.done_bytes(), MB);
        let retry = p.next(|_| 0.0).unwrap();
        let head = p.begin_write(retry.seg, MB);
        assert_eq!(p.written_prefix(), 0);
        p.finish_write(head, true);
        assert_eq!(p.written_prefix(), 2 * MB);
        assert!(p.is_complete());
    }

    #[test]
    fn initial_split_is_aligned_and_covers_file() {
        let mut p = Planner::new(100 * MB + 7, PlanConfig::default(), &[]);
        let a = p.initial(8);
        assert_eq!(a.len(), 8);
        assert_eq!(a[0].start, 0);
        assert_eq!(a.last().unwrap().end, 100 * MB + 7);
        for w in a.windows(2) {
            assert_eq!(w[0].end, w[1].start);
            assert_eq!(w[0].end % 4096, 0);
        }
    }

    #[test]
    fn small_file_gets_one_segment() {
        let mut p = Planner::new(300 * 1024, PlanConfig::default(), &[]);
        assert_eq!(p.initial(8).len(), 1);
    }

    #[test]
    fn steal_cuts_ahead_of_guard_and_clips_owner() {
        let cfg = PlanConfig::default();
        let mut p = Planner::new(64 * MB, cfg, &[]);
        let a = p.initial(1)[0];
        p.accept(a.seg, MB);
        let b = p.next(|_| 1.0).expect("bölünmeli");
        assert!(b.start >= MB + cfg.guard);
        // Sahip yeni sınırı aşan veriyi yazamaz.
        let acc = p.accept(a.seg, 64 * MB);
        assert_eq!(acc.offset + acc.len, b.start);
        assert!(acc.stop);
    }

    #[test]
    fn slow_owner_keeps_only_its_share_when_stolen() {
        let mut p = Planner::new(16 * MB, PlanConfig::default(), &[]);
        let a = p.initial(2);
        let (slow, fast) = (a[0].seg, a[1].seg);
        // Yavaş sahip 0,1 MB/s, diğeri 4 MB/s: çalan, kalanın ~%97'sini alır.
        let b = p
            .next(|id| {
                if id == slow {
                    1e5
                } else if id == fast {
                    4e6
                } else {
                    0.0
                }
            })
            .expect("bölünmeli");
        assert_eq!(b.end, 8 * MB);
        assert!(b.start < a[0].start + MB / 2, "{}", b.start);
        // Sondaki küçük kalanlar da paylaşılır (1 MB'ın altı).
        let mut p = Planner::new(MB, PlanConfig::default(), &[]);
        let a = p.initial(1)[0];
        p.accept(a.seg, MB / 4);
        assert!(p.next(|_| 1e6).is_some());
    }

    #[test]
    fn fast_segments_are_not_stolen_and_guard_scales_with_rate() {
        let cfg = PlanConfig::default();
        let mut p = Planner::new(64 * MB, cfg, &[]);
        let a = p.initial(1)[0];
        // Hız ölçülmeden bölünmez (yanıt yolda olabilir).
        assert_eq!(p.next(|_| 0.0), None);
        // 1 GB/s: kalan 64 MiB ~0,07 sn sürer, bölmeye değmez.
        assert_eq!(p.next(|_| 1e9), None);
        // 8 MB/s: bölünür, koruma payı 0,1 sn × 8 MB = 0,8 MB.
        let b = p.next(|_| 8e6).expect("bölünmeli");
        assert!(b.start >= a.start + 800_000);
    }

    /// Çalan, isteğinin ilk baytını bekler: sahip o süre kadar fazla iş tutar, ikisi birlikte biter.
    #[test]
    fn steal_accounts_for_request_delay() {
        let cfg = PlanConfig {
            delay_secs: 0.2,
            ..Default::default()
        };
        let mut p = Planner::new(8 * MB, cfg, &[]);
        let a = p.initial(1)[0];
        let rate = 2.0 * MB as f64;
        let b = p.next(|_| rate).expect("bölünmeli");
        let owner = (b.start - a.start) as f64 / rate;
        let thief = 0.2 + (b.end - b.start) as f64 / rate;
        assert!((owner - thief).abs() < 0.02, "{owner} / {thief}");
    }

    /// Aynı anda boşalan bağlantılar aynı kuyruğu paylaşır: yanıtı yolda olan çalınmış parça da
    /// bölünebilir. İlk dağıtımın ölçülmemiş parçası ise bölünmez.
    #[test]
    fn several_idle_connections_share_one_tail() {
        let cfg = PlanConfig {
            delay_secs: 0.1,
            ..Default::default()
        };
        let mut p = Planner::new(16 * MB, cfg, &[]);
        let a = p.initial(1)[0];
        assert!(p.next(|_| 0.0).is_none());
        let rate = 2.0 * MB as f64;
        let of = |id| if id == a.seg { rate } else { 0.0 };
        for _ in 0..3 {
            p.next(of).expect("bölünmeli");
        }
        let segs = p.segments();
        assert_eq!(segs.len(), 4);
        assert_eq!(segs.last().unwrap().end, 16 * MB);
        for w in segs.windows(2) {
            assert_eq!(w[0].end, w[1].start);
        }
        // Tek bağlantı 8 sn sürerdi; dördü birlikte en geç ~2,2 sn'de biter.
        let last = segs
            .iter()
            .map(|s| {
                let wait = if s.id == a.seg { 0.0 } else { 0.1 };
                wait + (s.end - s.pos) as f64 / rate
            })
            .fold(0.0, f64::max);
        assert!(last < 2.3, "{last}");
    }

    /// İlk bağlantı dosyanın başını getirir, sonra kendi payının kalanını sürdürür: bütün
    /// bağlantıların payı eşittir. Devam da eksik sayılır (duraklatmada kaybolmaz).
    #[test]
    fn head_connection_gets_an_equal_share() {
        let size = 96 * MB;
        let mut p = Planner::new(size, PlanConfig::default(), &[]);
        let head = p.reserve_head(2 * MB, 8).unwrap();
        assert!(p.has_follow());
        let rest = p.initial(7);
        assert_eq!(rest.len(), 7);
        assert_eq!(rest[0].start, 12 * MB);
        assert!(rest.iter().all(|a| a.end - a.start == 12 * MB));
        assert_eq!(p.done_ranges(), vec![]);
        assert!(p.accept(head.seg, 2 * MB).stop);
        let a = p.next(|_| 0.0).unwrap();
        assert_eq!((a.start, a.end), (2 * MB, 12 * MB));
        assert_eq!(p.done_ranges(), vec![(0, 2 * MB)]);
        // Baş bağlantısı koparsa ya da herkes boşta kalırsa devam başkasına geçer.
        let mut p = Planner::new(size, PlanConfig::default(), &[]);
        let head = p.reserve_head(2 * MB, 8).unwrap();
        p.accept(head.seg, MB);
        p.abort(head.seg);
        assert_eq!(p.next(|_| 0.0).unwrap().start, MB);
        let mut p = Planner::new(size, PlanConfig::default(), &[]);
        p.reserve_head(2 * MB, 8).unwrap();
        p.initial(7);
        assert_eq!(p.next(|_| 0.0).unwrap().start, 2 * MB);
        // Pay başla kapanıyorsa ayrılacak devam yok.
        let mut p = Planner::new(8 * MB, PlanConfig::default(), &[]);
        p.reserve_head(2 * MB, 8).unwrap();
        assert!(!p.has_follow());
    }

    #[test]
    fn resume_skips_done_ranges() {
        let p = Planner::new(
            10 * MB,
            PlanConfig::default(),
            &[(0, 4 * MB), (6 * MB, 10 * MB)],
        );
        assert_eq!(p.done_bytes(), 8 * MB);
        assert_eq!(p.done_ranges(), vec![(0, 4 * MB), (6 * MB, 10 * MB)]);
    }

    /// Rastgele hızlar, kopmalar ve parça boyutlarıyla simülasyon.
    /// `head` > 0: dosyanın başı yoklamadan gelir (`reserve_head`).
    fn simulate(
        size: u64,
        conns: usize,
        head: u64,
        speeds: Vec<u64>,
        drops: Vec<bool>,
    ) -> (Vec<u8>, u64) {
        let cfg = PlanConfig {
            align: 4096,
            min_split: 64 * 1024,
            guard: 16 * 1024,
            guard_secs: 0.0,
            min_steal_eta: 0.0,
            steal_min: 64 * 1024,
            ..Default::default()
        };
        let mut p = Planner::new(size, cfg, &[]);
        let mut written = vec![0u8; size as usize];
        let first = p.reserve_head(head, conns);
        let own = usize::from(first.is_some());
        let mut slots: Vec<Option<Assignment>> = first
            .into_iter()
            .chain(p.initial(conns - own))
            .map(Some)
            .collect();
        slots.resize(conns, None);
        let mut received = 0u64;
        let mut tick = 0usize;
        while !p.is_complete() {
            tick += 1;
            assert!(tick < 1_000_000, "ilerlemiyor");
            // Duraklatılsa kaydedilecek aralıklar her an tam olmalı.
            let saved: u64 = p.done_ranges().iter().map(|(a, b)| b - a).sum();
            assert_eq!(saved, p.done_bytes());
            for (c, slot) in slots.iter_mut().enumerate() {
                let Some(asg) = *slot else {
                    *slot = p.next(|id| speeds[id as usize % speeds.len()] as f64);
                    continue;
                };
                if drops[(tick + c) % drops.len()] && tick.is_multiple_of(7) {
                    p.abort(asg.seg);
                    *slot = None;
                    continue;
                }
                let chunk = speeds[c % speeds.len()].max(1);
                received += chunk;
                let acc = p.accept(asg.seg, chunk);
                for b in acc.offset..acc.offset + acc.len {
                    written[b as usize] += 1;
                }
                if acc.stop {
                    *slot = None;
                }
            }
        }
        (written, received)
    }

    #[test]
    fn segments_snapshot_tracks_progress_and_steal() {
        let mut p = Planner::new(16 << 20, PlanConfig::default(), &[]);
        let a = p.initial(2);
        assert_eq!(a.len(), 2);
        p.accept(a[0].seg, 1 << 20);
        // İkinci segment biterse birinci segmentten iş çalınır.
        p.accept(a[1].seg, a[1].end - a[1].start);
        let stolen = p.next(|_| 1_000_000.0).expect("iş çalınmalı");
        let segs = p.segments();
        assert_eq!(segs.len(), 2);
        assert_eq!(segs[0].start, 0);
        assert_eq!(segs[0].pos, 1 << 20);
        assert_eq!(segs[0].end, stolen.start);
        assert_eq!(segs[1].start, stolen.start);
        assert_eq!(segs[1].pos, stolen.start);
        assert_eq!(segs[1].end, stolen.end);
    }

    fn open_segments(size: u64, n: usize) -> (Planner, Vec<Assignment>) {
        let mut p = Planner::new(size, PlanConfig::default(), &[]);
        let first = p.next(|_| 0.0).unwrap();
        let mut all = vec![first];
        for i in 1..n as u64 {
            let last = all.last().unwrap().seg;
            let keep = size / n as u64;
            all.push(p.split_after(last, keep).unwrap());
            assert_eq!(all[i as usize].end, size);
        }
        (p, all)
    }

    #[test]
    fn rescued_tail_is_written_once_and_its_owner_stops() {
        let (mut p, segs) = open_segments(2 * MB, 2);
        let (a, b) = (segs[0].seg, segs[1].seg);
        assert!(p.tails(MB / 2).is_empty(), "uzun kuyruk sigortalanmaz");
        let acc = p.begin_write(b, 700 * 1024);
        p.finish_write(acc, true);
        let (seg, from, end) = p.tails(MB / 2)[0];
        assert_eq!((seg, end), (b, 2 * MB));
        // Asıl bağlantı bu arada biraz daha yazdı: yalnız kalan kısım alınır.
        let acc = p.begin_write(b, 10_000);
        p.finish_write(acc, true);
        let got = p.rescue(seg, end).unwrap();
        assert_eq!((got.offset, got.len), (from + 10_000, end - from - 10_000));
        p.finish_write(got, true);
        assert!(p.remaining(b).is_none());
        assert!(p.rescue(seg, end).is_none(), "ikinci kurtarma yazmaz");
        let late = p.begin_write(b, 4096);
        assert!(late.len == 0 && late.stop);
        let acc = p.begin_write(a, MB);
        p.finish_write(acc, true);
        assert!(p.is_complete());
    }

    #[test]
    fn tail_split_meanwhile_is_not_rescued() {
        let (mut p, segs) = open_segments(2 * MB, 2);
        let (seg, _, end) = p.tails(2 * MB)[1];
        assert_eq!(seg, segs[1].seg);
        p.split_after(seg, MB / 4).unwrap();
        assert!(p.rescue(seg, end).is_none());
    }

    #[test]
    fn only_an_unstarted_neighbour_moves_to_the_open_response() {
        let (mut p, segs) = open_segments(2 * MB, 2);
        let at = segs[1].start;
        assert!(p.take_unstarted(at + 1, 2 * MB).is_none());
        let moved = p.take_unstarted(at, 2 * MB).unwrap();
        assert_eq!((moved.start, moved.end), (at, 2 * MB));
        assert!(p.remaining(segs[1].seg).is_none());
        let acc = p.begin_write(moved.seg, 1000);
        p.finish_write(acc, true);
        assert!(
            p.take_unstarted(at, 2 * MB).is_none(),
            "başlamış iş taşınmaz"
        );
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]
        #[test]
        fn every_byte_written_exactly_once(
            size in 1u64..3_000_000,
            conns in 1usize..12,
            head in 0u64..400_000,
            speeds in proptest::collection::vec(512u64..200_000, 1..8),
            drops in proptest::collection::vec(any::<bool>(), 1..16),
        ) {
            let (written, _) = simulate(size, conns, head, speeds, drops);
            prop_assert!(written.iter().all(|&n| n == 1));
        }
    }

    #[test]
    fn open_connections_share_the_last_seconds() {
        // Uzak sunucu: ilk yanıt 0,54 sn (kurulum dahil), gidiş dönüş 0,135 sn.
        let cfg = PlanConfig {
            min_steal_eta: 1.62,
            guard_secs: 0.5,
            delay_secs: 0.54,
            steal_min: 256 << 10,
            ..Default::default()
        };
        let mut p = Planner::new(2_000_000, cfg, &[]);
        let owner = p.initial(1)[0].seg;
        p.accept(owner, 1_000_000);
        // 1 MB/sn'de 1 sn iş: yeni bağlantı yetişemez, açık olan yetişir.
        assert!(p.next(|_| 1e6).is_none());
        let a = p.next_open(0.135, 0.0, |_| 1e6).expect("bölünmeli");
        assert!(a.end == 2_000_000 && a.start > 1_500_000);
        assert!(p.was_cut(owner) && !p.was_cut(owner));
        // Ezilmiş akışın elindeki son parça: denk bağlantı bölmez, çok hızlısı neredeyse hepsini alır.
        let mut q = Planner::new(120_000, cfg, &[]);
        let crushed = q.initial(1)[0].seg;
        assert!(q.next_open(0.135, 0.0, |_| 40e3).is_none());
        let a = q.next_open(0.135, 2e6, |_| 40e3).expect("alınmalı");
        assert!(a.start < 24_000 && a.end == 120_000, "{a:?}");
        assert!(q.was_cut(crushed));
        // Küçük dosyada parça alt sınırı çalma sınırından küçüktür; bu, temkinli kip değildir.
        let small = PlanConfig {
            min_split: 16 << 10,
            ..cfg
        };
        let mut s = Planner::new(500_000, small, &[]);
        let slow = s.initial(1)[0].seg;
        assert!(s.next(|_| 100e3).is_none());
        // Yolda kayıp varsa taze bağlantı küçük parçayı da böler.
        s.relieve(100e3);
        assert!(s.next(|_| 100e3).is_some_and(|a| a.end == 500_000));
        assert!(s.was_cut(slow));
        let mut s = Planner::new(500_000, small, &[]);
        s.initial(1);
        s.cautious();
        s.relieve(100e3);
        assert!(s.next(|_| 100e3).is_none());
        // Bağlantı sınırlı sunucuda sık kesim yok.
        p.cautious();
        assert!(p.next_open(0.135, 9e6, |_| 1e6).is_none());
        assert!(p.next_open(0.135, 0.0, |_| 1e6).is_none());
    }
}
