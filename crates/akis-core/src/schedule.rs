//! Kuyruk zamanlaması (MDM E03, E04, E05): açılışta başlatma, belirli saatte başlatma ve
//! durdurma (bir kez, her gün veya seçili günler), dosya başına yeniden deneme, kuyruk sürerken
//! uyanık tutma ve kuyruk bitince yapılacak iş.
//!
//! Saatler yerel saat dilimindedir. Bilgisayar uyurken kaçırılan saat uyanınca bir kez işlenir;
//! aynı aralıkta hem başlatma hem durdurma kaçırıldıysa daha sonra olanı geçerlidir. Uygulama
//! kapalıyken geçen saatler sonradan işlenmez.

use std::path::PathBuf;

use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{ToSpan, ZonedDateTime as Zoned};
use serde::{Deserialize, Serialize};

/// Dosya başına en çok yeniden deneme.
pub const MAX_RETRIES: u32 = 10;
/// Kaçırılan saatler en çok bu kadar gün geriye bakılarak aranır.
const LOOKBACK_DAYS: i64 = 8;

/// Tetiklenmenin tekrarı.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Repeat {
    /// Yalnızca bu tarihte (YYYY-AA-GG).
    Once {
        date: String,
    },
    Daily,
    /// Haftanın günleri: 1 Pazartesi … 7 Pazar.
    Days {
        days: Vec<u8>,
    },
}

/// Günün belli bir dakikasında tetiklenme.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trigger {
    /// Gece yarısından beri dakika (0–1439).
    pub at: u16,
    pub repeat: Repeat,
}

/// Kuyruk bitince (E05). Kapatma, uyutma ve hazırda bekletme geri sayımdan sonra yapılır.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum AfterQueue {
    #[default]
    Nothing,
    /// Bu dosyayı varsayılan uygulamasıyla aç.
    Open {
        path: PathBuf,
    },
    /// Akış'tan çık.
    Quit,
    Sleep,
    Hibernate,
    Shutdown,
}

impl AfterQueue {
    /// Bilgisayarın durumunu değiştiren işler geri sayımla yapılır.
    pub fn needs_countdown(&self) -> bool {
        matches!(
            self,
            Self::Quit | Self::Sleep | Self::Hibernate | Self::Shutdown
        )
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Schedule {
    /// Uygulama (veya `akis daemon`) açılınca başlat.
    pub on_launch: bool,
    pub start: Option<Trigger>,
    pub stop: Option<Trigger>,
    /// Kuyrukta başarısız olan dosya sonuna alınıp en çok bu kadar yeniden denenir.
    pub retries: u32,
    /// Kuyruk sürerken bilgisayar kendiliğinden uyumasın (E04).
    pub keep_awake: bool,
    pub when_done: AfterQueue,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ScheduleError {
    #[error("saat geçersiz: {0} (0–1439 dakika olmalı)")]
    BadTime(u16),
    #[error("tarih geçersiz: {0} (YYYY-AA-GG)")]
    BadDate(String),
    #[error("gün seçilmedi")]
    NoDays,
    #[error("gün geçersiz: {0} (1 Pazartesi … 7 Pazar)")]
    BadDay(u8),
    #[error("yeniden deneme en çok {MAX_RETRIES} olabilir")]
    TooManyRetries,
    #[error("bitince açılacak dosya tam yol olmalı")]
    RelativePath,
    #[error("bu sistemde hazırda bekletme yok")]
    NoHibernate,
}

impl Trigger {
    fn validate(&mut self) -> Result<(), ScheduleError> {
        if self.at >= 24 * 60 {
            return Err(ScheduleError::BadTime(self.at));
        }
        match &mut self.repeat {
            Repeat::Once { date } => {
                let d: Date = date
                    .trim()
                    .parse()
                    .map_err(|_| ScheduleError::BadDate(date.clone()))?;
                *date = d.to_string();
            }
            Repeat::Daily => {}
            Repeat::Days { days } => {
                if let Some(&bad) = days.iter().find(|d| !(1..=7).contains(*d)) {
                    return Err(ScheduleError::BadDay(bad));
                }
                days.sort_unstable();
                days.dedup();
                if days.is_empty() {
                    return Err(ScheduleError::NoDays);
                }
            }
        }
        Ok(())
    }

    fn on(&self, d: Date) -> bool {
        match &self.repeat {
            Repeat::Once { date } => date.parse::<Date>().is_ok_and(|x| x == d),
            Repeat::Daily => true,
            Repeat::Days { days } => days.contains(&(d.weekday().to_monday_one_offset() as u8)),
        }
    }

    /// O günkü tetiklenme anı. Yaz saati geçişinde olmayan saat ileri kayar, iki kez yaşanan
    /// saat ilkinde tetiklenir.
    fn instant(&self, d: Date, tz: &TimeZone) -> Option<Zoned> {
        let (h, m) = ((self.at / 60) as i8, (self.at % 60) as i8);
        d.at(h, m, 0, 0).to_zoned_datetime(tz.clone()).ok()
    }

    /// `(after, until]` aralığındaki son tetiklenme.
    pub fn last_between(&self, after: &Zoned, until: &Zoned) -> Option<Zoned> {
        if until <= after {
            return None;
        }
        let tz = until.time_zone();
        let floor = until.date().checked_sub(LOOKBACK_DAYS.days()).ok()?;
        let mut d = until.date();
        while d >= after.date().max(floor) {
            if self.on(d)
                && let Some(t) = self.instant(d, tz)
                && &t > after
                && &t <= until
            {
                return Some(t);
            }
            d = d.yesterday().ok()?;
        }
        None
    }

    /// `now`dan sonraki ilk tetiklenme (en çok bir yıl ileri).
    pub fn next_after(&self, now: &Zoned) -> Option<Zoned> {
        let tz = now.time_zone();
        let mut d = now.date();
        for _ in 0..=366 {
            if self.on(d)
                && let Some(t) = self.instant(d, tz)
                && &t > now
            {
                return Some(t);
            }
            d = d.tomorrow().ok()?;
        }
        None
    }
}

impl Schedule {
    /// Tarihleri ve günleri düzene sokar, geçersizse reddeder.
    pub fn normalize(mut self) -> Result<Self, ScheduleError> {
        for t in [&mut self.start, &mut self.stop].into_iter().flatten() {
            t.validate()?;
        }
        if self.retries > MAX_RETRIES {
            return Err(ScheduleError::TooManyRetries);
        }
        match &self.when_done {
            AfterQueue::Open { path } if !path.is_absolute() => {
                return Err(ScheduleError::RelativePath);
            }
            AfterQueue::Hibernate if !crate::power::CAN_HIBERNATE => {
                return Err(ScheduleError::NoHibernate);
            }
            _ => {}
        }
        Ok(self)
    }

    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }

    /// `(after, until]` aralığında ne yapılmalı: `Some(true)` başlat, `Some(false)` durdur.
    pub fn due(&self, after: &Zoned, until: &Zoned) -> Option<bool> {
        let start = self
            .start
            .as_ref()
            .and_then(|t| t.last_between(after, until));
        let stop = self
            .stop
            .as_ref()
            .and_then(|t| t.last_between(after, until));
        match (start, stop) {
            (Some(a), Some(b)) => Some(a > b),
            (Some(_), None) => Some(true),
            (None, Some(_)) => Some(false),
            (None, None) => None,
        }
    }
}

/// Unix milisaniyesi.
pub fn millis(z: &Zoned) -> i64 {
    z.timestamp().as_millisecond()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> Zoned {
        format!("{s}[Europe/Berlin]").parse().unwrap()
    }

    fn trig(at: u16, repeat: Repeat) -> Trigger {
        Trigger { at, repeat }
    }

    #[test]
    fn daily_fires_once_in_its_window() {
        let t = trig(3 * 60, Repeat::Daily);
        assert!(
            t.last_between(&at("2026-12-07T02:59"), &at("2026-12-07T03:00"))
                .is_some()
        );
        assert!(
            t.last_between(&at("2026-12-07T03:00"), &at("2026-12-07T03:01"))
                .is_none()
        );
        // Uykudan uyanınca kaçırılan saat bir kez işlenir; en son olanı döner.
        let late = t
            .last_between(&at("2026-12-05T12:00"), &at("2026-12-07T08:00"))
            .unwrap();
        assert_eq!(late, at("2026-12-07T03:00"));
        assert_eq!(
            t.next_after(&at("2026-12-07T03:00")).unwrap(),
            at("2026-12-08T03:00")
        );
    }

    #[test]
    fn days_and_once() {
        // 2026-12-07 Pazartesi.
        let t = trig(9 * 60 + 30, Repeat::Days { days: vec![6, 7] });
        assert_eq!(
            t.next_after(&at("2026-12-07T10:00")).unwrap(),
            at("2026-12-12T09:30")
        );
        let o = trig(
            0,
            Repeat::Once {
                date: "2026-12-24".into(),
            },
        );
        assert_eq!(
            o.next_after(&at("2026-12-07T10:00")).unwrap(),
            at("2026-12-24T00:00")
        );
        assert!(o.next_after(&at("2026-12-24T00:00")).is_none());
    }

    #[test]
    fn dst_gap_moves_forward() {
        // 2027-03-28 Berlin'de 02:00–03:00 yaşanmaz; 02:30 tetiklenmesi 03:30'a kayar.
        let t = trig(2 * 60 + 30, Repeat::Daily);
        let n = t.next_after(&at("2027-03-28T01:00")).unwrap();
        assert_eq!(n.timestamp(), at("2027-03-28T03:30").timestamp());
    }

    #[test]
    fn later_of_start_and_stop_wins() {
        let s = Schedule {
            start: Some(trig(3 * 60, Repeat::Daily)),
            stop: Some(trig(7 * 60, Repeat::Daily)),
            ..Default::default()
        };
        assert_eq!(
            s.due(&at("2026-12-07T02:00"), &at("2026-12-07T04:00")),
            Some(true)
        );
        assert_eq!(
            s.due(&at("2026-12-07T02:00"), &at("2026-12-07T08:00")),
            Some(false)
        );
        assert_eq!(
            s.due(&at("2026-12-07T08:00"), &at("2026-12-07T09:00")),
            None
        );
    }

    #[test]
    fn normalize_checks_input() {
        let bad = |s: Schedule| s.normalize().unwrap_err();
        let mut s = Schedule {
            start: Some(trig(1440, Repeat::Daily)),
            ..Default::default()
        };
        assert_eq!(bad(s.clone()), ScheduleError::BadTime(1440));
        s.start = Some(trig(0, Repeat::Days { days: vec![] }));
        assert_eq!(bad(s.clone()), ScheduleError::NoDays);
        s.start = Some(trig(
            0,
            Repeat::Once {
                date: "24.12.2026".into(),
            },
        ));
        assert!(matches!(bad(s.clone()), ScheduleError::BadDate(_)));
        s.start = Some(trig(
            0,
            Repeat::Days {
                days: vec![7, 1, 1],
            },
        ));
        let ok = s.clone().normalize().unwrap();
        assert_eq!(ok.start.unwrap().repeat, Repeat::Days { days: vec![1, 7] });
        s.when_done = AfterQueue::Open {
            path: "göreli.txt".into(),
        };
        assert_eq!(bad(s), ScheduleError::RelativePath);
    }
}
