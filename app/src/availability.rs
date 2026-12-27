//! Check only the configured TCP port of saved profiles. Never send login data.
use crate::{App, Job, Message, Profile};
use iced::{
    Task,
    futures::{StreamExt, stream},
    task,
};
use std::{
    collections::{BTreeSet, HashMap},
    io::ErrorKind,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Live,
    Connecting,
    Certificate,
    Interrupted,
    Unknown,
    Checking,
    Available,
    Refused,
    NoResponse,
    Unresolved,
}

#[derive(Default)]
pub struct Monitor {
    results: HashMap<String, (Status, Instant)>,
    generation: u64,
    remaining: usize,
    task: Option<task::Handle>,
}

impl Monitor {
    pub fn checking(&self) -> bool {
        self.remaining > 0
    }
    pub fn reset(&mut self) {
        if let Some(handle) = self.task.take() {
            handle.abort();
        }
        self.generation += 1;
        self.remaining = 0;
        self.results.clear();
    }
    pub fn receive(&mut self, generation: u64, endpoint: String, status: Status) {
        if self.generation != generation || !self.checking() {
            return;
        }
        self.results.insert(endpoint, (status, Instant::now()));
        self.remaining -= 1;
        if self.remaining == 0 {
            self.task = None;
        }
    }
    fn start(&mut self, targets: BTreeSet<String>) -> Job {
        if self.checking() || targets.is_empty() {
            return Task::none();
        }
        self.reset();
        self.remaining = targets.len();
        for endpoint in &targets {
            self.results
                .insert(endpoint.clone(), (Status::Checking, Instant::now()));
        }
        let generation = self.generation;
        let checks = stream::iter(targets)
            .map(|endpoint| async move {
                let result = check(&endpoint).await;
                (endpoint, result)
            })
            .buffer_unordered(4);
        let (job, handle) = Task::run(checks, move |(endpoint, status)| {
            Message::Checked(generation, endpoint, status)
        })
        .abortable();
        self.task = Some(handle);
        job
    }
}

impl App {
    pub fn refresh_status(&mut self) -> Job {
        let targets = self
            .saved
            .iter()
            .filter(|p| !self.matching_tab(p).is_some_and(|t| t.error.is_none()))
            .filter(|p| p.route.direct())
            .filter_map(Profile::endpoint)
            .collect();
        self.monitor.start(targets)
    }
    pub fn status(&self, p: &Profile) -> Status {
        let tab = self.matching_tab(p);
        if let Some(t) = tab
            && t.error.is_none()
        {
            return if t.live() {
                Status::Live
            } else if t.cert.is_some() {
                Status::Certificate
            } else {
                Status::Connecting
            };
        }
        if p.route.direct()
            && let Some(key) = p.endpoint()
            && let Some((result, time)) = self.monitor.results.get(&key)
            && (*result == Status::Checking || time.elapsed() < Duration::from_secs(120))
        {
            return *result;
        }
        if tab.is_some() {
            Status::Interrupted
        } else {
            Status::Unknown
        }
    }
}

async fn check(endpoint: &str) -> Status {
    match tokio::time::timeout(
        Duration::from_secs(3),
        tokio::net::TcpStream::connect(endpoint),
    )
    .await
    {
        Ok(Ok(_)) => Status::Available,
        Ok(Err(e)) if e.kind() == ErrorKind::ConnectionRefused => Status::Refused,
        Ok(Err(e)) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::InvalidInput) => {
            Status::Unresolved
        }
        _ => Status::NoResponse,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test(flavor = "current_thread")]
    async fn local_port_observation_sends_no_payload() {
        use std::io::Read;
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap().to_string();
        assert_eq!(check(&address).await, Status::Available);
        let (mut socket, _) = listener.accept().unwrap();
        assert_eq!(socket.read(&mut [0; 1]).unwrap(), 0);
        drop(listener);
        assert!(matches!(
            check(&address).await,
            Status::Refused | Status::NoResponse
        ));
    }
    #[test]
    fn stale_results_are_discarded_when_disabled() {
        let mut monitor = Monitor {
            remaining: 1,
            ..Default::default()
        };
        monitor.reset();
        monitor.receive(0, "demo:3389".into(), Status::Available);
        assert!(!monitor.checking() && monitor.results.is_empty());
    }
}
