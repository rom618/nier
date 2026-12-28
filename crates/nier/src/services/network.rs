use crate::util::sync::lock;
use async_trait::async_trait;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::oneshot;

pub const QUICK: Duration = Duration::from_secs(15);
pub const QUICK_FOR: Duration = Duration::from_secs(5 * 60);
pub const SLOW: Duration = Duration::from_secs(60);
pub const BETWEEN: Duration = Duration::from_secs(2);
const REACHED_NEEDED: u32 = 2;
const CONNECT_LIMIT: Duration = Duration::from_secs(10);

/// Host and port only: an URL may carry a key, which is never kept.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Address {
    pub host: String,
    pub port: u16,
}

impl Address {
    pub fn of(url: &str) -> Option<Address> {
        let url = reqwest::Url::parse(url).ok()?;
        let host = url.host_str()?.trim_start_matches('[').trim_end_matches(']').to_string();
        Some(Address { host, port: url.port_or_known_default()? })
    }

    pub fn parse(text: &str) -> Option<Address> {
        let (host, port) = text.trim().rsplit_once(':')?;
        (!host.is_empty()).then_some(())?;
        Some(Address { host: host.to_string(), port: port.parse().ok()? })
    }

    pub fn to_line(&self) -> String {
        format!("{}:{}", self.host, self.port)
    }
}

#[async_trait]
pub trait Network: Send + Sync {
    /// Name lookup and TCP connect, nothing sent.
    async fn reach(&self, address: &Address) -> bool;
    async fn sleep(&self, time: Duration);
}

pub struct TcpNetwork;

#[async_trait]
impl Network for TcpNetwork {
    async fn reach(&self, address: &Address) -> bool {
        let connect = tokio::net::TcpStream::connect((address.host.as_str(), address.port));
        matches!(tokio::time::timeout(CONNECT_LIMIT, connect).await, Ok(Ok(_)))
    }

    async fn sleep(&self, time: Duration) {
        tokio::time::sleep(time).await;
    }
}

/// A network with its own clock: a sleep moves the clock at once.
#[derive(Default)]
pub struct FakeNetwork {
    now: Mutex<Duration>,
    up: AtomicBool,
    script: Mutex<VecDeque<bool>>,
    asked: Mutex<Vec<(Duration, Address)>>,
}

impl FakeNetwork {
    pub fn set_up(&self, up: bool) {
        self.up.store(up, Ordering::SeqCst);
    }

    pub fn script(&self, answers: &[bool]) {
        lock(&self.script).extend(answers);
    }

    pub fn now(&self) -> Duration {
        *lock(&self.now)
    }

    pub fn asked(&self) -> Vec<(Duration, Address)> {
        lock(&self.asked).clone()
    }
}

#[async_trait]
impl Network for FakeNetwork {
    async fn reach(&self, address: &Address) -> bool {
        lock(&self.asked).push((self.now(), address.clone()));
        lock(&self.script).pop_front().unwrap_or_else(|| self.up.load(Ordering::SeqCst))
    }

    async fn sleep(&self, time: Duration) {
        *lock(&self.now) += time;
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
}

pub struct Watch {
    net: Arc<dyn Network>,
    loops: Mutex<HashMap<Address, Vec<oneshot::Sender<()>>>>,
    held: Mutex<HashMap<i64, i64>>,
    caught: Mutex<HashSet<i64>>,
    followed: Mutex<HashSet<i64>>,
}

impl Watch {
    pub fn new(net: Arc<dyn Network>) -> Self {
        Self { net, loops: Mutex::default(), held: Mutex::default(), caught: Mutex::default(), followed: Mutex::default() }
    }

    pub fn caught(&self, thread_id: i64) {
        lock(&self.caught).insert(thread_id);
    }

    pub fn take_caught(&self, thread_id: i64) -> bool {
        lock(&self.caught).remove(&thread_id)
    }

    /// False when this cut is already followed.
    pub fn follow(&self, event_id: i64) -> bool {
        lock(&self.followed).insert(event_id)
    }

    pub fn followed(&self, event_id: i64) {
        lock(&self.followed).remove(&event_id);
    }

    /// Notes the conversation and its newest cut; false when it already waits.
    pub fn hold(&self, thread_id: i64, event_id: i64) -> bool {
        let mut held = lock(&self.held);
        let first = !held.contains_key(&thread_id);
        let newest = held.entry(thread_id).or_insert(event_id);
        *newest = (*newest).max(event_id);
        first
    }

    pub fn held(&self, thread_id: i64) -> Option<i64> {
        lock(&self.held).get(&thread_id).copied()
    }

    pub fn release(&self, thread_id: i64) -> Option<i64> {
        lock(&self.held).remove(&thread_id)
    }

    pub async fn sleep(&self, time: Duration) {
        self.net.sleep(time).await;
    }

    pub async fn reach(&self, address: &Address) -> bool {
        self.net.reach(address).await
    }

    /// Answers once `address` is reached twice in a row; one probe loop per address, which ends when nobody listens any more.
    pub fn back(self: &Arc<Self>, address: Address) -> oneshot::Receiver<()> {
        let (tell, told) = oneshot::channel();
        let mut loops = lock(&self.loops);
        let first = !loops.contains_key(&address);
        loops.entry(address.clone()).or_default().push(tell);
        if first {
            tokio::spawn(self.clone().probe(address));
        }
        told
    }

    fn still_listened(&self, address: &Address) -> bool {
        let mut loops = lock(&self.loops);
        let Some(waiters) = loops.get_mut(address) else { return false };
        waiters.retain(|w| !w.is_closed());
        let listened = !waiters.is_empty();
        if !listened {
            loops.remove(address);
        }
        listened
    }

    async fn probe(self: Arc<Self>, address: Address) {
        let (mut waited, mut reached) = (Duration::ZERO, 0);
        while reached < REACHED_NEEDED {
            let pause = if waited < QUICK_FOR { QUICK } else { SLOW };
            self.net.sleep(pause).await;
            waited += pause;
            if !self.still_listened(&address) {
                return;
            }
            reached = if self.net.reach(&address).await { reached + 1 } else { 0 };
        }
        let waiters = lock(&self.loops).remove(&address).unwrap_or_default();
        for (at, waiter) in waiters.into_iter().filter(|w| !w.is_closed()).enumerate() {
            if at > 0 {
                self.net.sleep(BETWEEN).await;
            }
            let _ = waiter.send(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn watch() -> (Arc<FakeNetwork>, Arc<Watch>) {
        let net = Arc::new(FakeNetwork::default());
        (net.clone(), Arc::new(Watch::new(net)))
    }

    fn api() -> Address {
        Address::of("https://api.invalid").unwrap()
    }

    fn times(net: &FakeNetwork) -> Vec<u64> {
        net.asked().iter().map(|(at, _)| at.as_secs()).collect()
    }

    async fn passed(net: &FakeNetwork, time: Duration) {
        while net.now() < time {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    #[test]
    fn an_address_keeps_host_and_port_and_no_key() {
        let of = |url: &str| Address::of(url).map(|a| a.to_line());
        assert_eq!(of(concat!("https://name:secret", "@gate.invalid/k/secret?key=secret")).as_deref(), Some("gate.invalid:443"));
        assert_eq!(of("http://[::1]:8080/v1").as_deref(), Some("::1:8080"));
        assert_eq!(Address::parse("::1:8080"), Some(Address { host: "::1".into(), port: 8080 }));
        assert_eq!(of("not an address"), None);
        assert_eq!(Address::parse(":1"), None);
    }

    #[tokio::test]
    async fn only_two_answers_in_a_row_count_as_back() {
        let (net, watch) = watch();
        net.script(&[false, true, false, true, true]);
        watch.back(api()).await.unwrap();
        assert_eq!(times(&net), [15, 30, 45, 60, 75]);
    }

    #[tokio::test]
    async fn every_waiter_shares_one_loop_and_is_told_two_seconds_after_the_one_before() {
        let (net, watch) = watch();
        net.set_up(true);
        let waiters = [watch.back(api()), watch.back(api()), watch.back(api())];
        for waiter in waiters {
            waiter.await.unwrap();
        }
        assert_eq!(times(&net), [15, 30]);
        assert_eq!(net.now(), Duration::from_secs(34));
    }

    #[tokio::test]
    async fn the_loop_slows_down_after_five_minutes_and_goes_on_while_somebody_waits() {
        let (net, watch) = watch();
        let mut waiter = watch.back(api());
        passed(&net, Duration::from_secs(2 * 3600)).await;
        assert!(waiter.try_recv().is_err());
        let at = times(&net);
        assert_eq!(&at[18..23], [285, 300, 360, 420, 480]);
        drop(waiter);
        tokio::time::sleep(Duration::from_millis(50)).await;
        let asked = net.asked().len();
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(net.asked().len(), asked);
    }
}
