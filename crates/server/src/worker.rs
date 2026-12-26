//! 서버와 함께 도는 스레드와, 거기서 밖으로 보내는 요청의 공통 설정.

use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel};
use std::time::Duration;
use ureq::config::ConfigBuilder;
use ureq::typestate::AgentScope;

/// 정한 시간마다 한 번씩 일하는 스레드. 서버가 꺼질 때 다음 차례를 기다리지 않고 끝낸다.
pub struct Worker {
    /// 버리면 스레드가 그만둔다.
    quit: Option<Sender<()>>,
    /// 스레드가 끝나면 끊긴다.
    ended: Receiver<()>,
}

/// 그만하라는 말을 들었는지 스레드가 보는 쪽.
pub struct Quit(Receiver<()>);

impl Quit {
    /// 스레드 없이 시험할 때 쓴다. 앞의 것을 버리면 그만하라는 말이 된다.
    #[cfg(test)]
    pub fn pair() -> (Sender<()>, Self) {
        let (quit, asked) = channel();
        (quit, Self(asked))
    }

    pub fn asked(&self) -> bool {
        self.0.try_recv() == Err(TryRecvError::Disconnected)
    }

    /// `time`이 지날 때까지 기다린다. 그만하라는 말을 들으면 바로 true로 돌아온다.
    fn wait(&self, time: Duration) -> bool {
        self.0.recv_timeout(time) == Err(RecvTimeoutError::Disconnected)
    }
}

impl Worker {
    pub fn spawn(name: &str, every: Duration, mut work: impl FnMut(&Quit) + Send + 'static) -> std::io::Result<Self> {
        let ((quit, asked), (running, ended)) = (channel(), channel::<()>());
        let run = move || {
            let (_running, quit) = (running, Quit(asked));
            loop {
                work(&quit);
                if quit.wait(every) {
                    return;
                }
            }
        };
        std::thread::Builder::new().name(name.into()).spawn(run)?;
        Ok(Self { quit: Some(quit), ended })
    }

    /// 그만하라고 알린다. 기다리지 않는다.
    pub fn quit(&mut self) {
        drop(self.quit.take());
    }

    /// 끝날 때까지 기다린다. 답이 없는 곳과 이야기하는 중이면 `limit`까지만 기다리고 false를 돌려준다.
    /// 파일은 한 번에 바꿔 쓰므로 중간에 끝나도 온전하다.
    pub fn join(mut self, limit: Duration) -> bool {
        self.quit();
        self.ended.recv_timeout(limit) == Err(RecvTimeoutError::Disconnected)
    }
}

/// HTTPS만 쓰고, 그쪽에서 다른 주소로 보내도 따라가지 않으므로 이 서버를 거쳐 집 안의 기기를 부를 수 없다.
pub fn outgoing(limit: Duration) -> ConfigBuilder<AgentScope> {
    // 이미 정해져 있으면 그대로 쓴다. ring은 양자 컴퓨터에 대비한 키 교환이 없어 권하지 않지만, C 빌드 도구가 필요 없다.
    #[expect(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    ureq::Agent::config_builder()
        .timeout_global(Some(limit))
        .user_agent("Mozilla/5.0 (compatible; homework-server)")
        .https_only(true)
        .max_redirects(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    const EVERY: Duration = Duration::from_secs(60 * 60);

    #[test]
    fn 기다리던_일을_바로_끝낸다() {
        let (tell, told) = channel();
        let worker = Worker::spawn("test", EVERY, move |quit| tell.send(quit.asked()).unwrap()).unwrap();
        assert!(!told.recv().unwrap());
        let started = Instant::now();
        assert!(worker.join(Duration::from_secs(5)) && started.elapsed() < Duration::from_secs(1));
        assert!(told.recv().is_err(), "한 번 더 일했다");

        // 답을 기다리느라 멈춰 있으면 정한 만큼만 기다리고, 풀리면 나머지는 하지 않는다.
        let ((release, blocked), (tell, told)) = (channel::<()>(), channel());
        let mut stuck = Worker::spawn("test", EVERY, move |quit| {
            let _ = blocked.recv();
            tell.send([quit.asked(), quit.asked()]).unwrap();
        })
        .unwrap();
        stuck.quit();
        assert!(!stuck.join(Duration::from_millis(50)));
        drop(release);
        assert_eq!(told.recv().unwrap(), [true, true]);
        assert!(told.recv().is_err());
    }
}
