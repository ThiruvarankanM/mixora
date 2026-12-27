use std::collections::HashMap;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread;
use std::time::Duration;

use mixora_core::{DataSource, Table};
use mixora_data::Reader;

use crate::Engine;

type Read = Result<Table, String>;

/// Reads every data source on a thread of its own, so a slow address holds up nothing else.
#[derive(Debug)]
pub(crate) struct DataReaders {
    running: HashMap<String, Running>,
    started: u64,
    sender: Sender<(String, u64, Read)>,
    receiver: Receiver<(String, u64, Read)>,
}

#[derive(Debug)]
struct Running {
    source: DataSource,
    number: u64,
    // Asks for another read now. The thread ends when this is dropped.
    reload: Sender<()>,
}

impl Default for DataReaders {
    fn default() -> Self {
        let (sender, receiver) = channel();
        Self {
            running: HashMap::new(),
            started: 0,
            sender,
            receiver,
        }
    }
}

impl DataReaders {
    fn start(&mut self, source: &DataSource) {
        if let Some(running) = self.running.get_mut(&source.name)
            && running.source.reads_like(source)
        {
            running.source = source.clone();
            return;
        }
        self.started += 1;
        let number = self.started;
        let (reload, asked) = channel();
        let results = self.sender.clone();
        let wanted = source.clone();
        let running = Running {
            source: source.clone(),
            number,
            reload,
        };
        self.running.insert(source.name.clone(), running);
        thread::spawn(move || {
            read(wanted, &asked, |name, read| {
                results.send((name, number, read)).is_ok()
            });
        });
    }

    pub(crate) fn stop(&mut self, name: &str) {
        self.running.remove(name);
    }

    pub(crate) fn reload(&self, name: &str) {
        if let Some(running) = self.running.get(name) {
            let _ = running.reload.send(());
        }
    }

    /// What was read since the last call, without what a stopped reader still sent.
    fn finished(&self) -> Vec<(String, Read)> {
        self.receiver
            .try_iter()
            .filter(|(name, number, _)| {
                self.running
                    .get(name)
                    .is_some_and(|running| running.number == *number)
            })
            .map(|(name, _, read)| (name, read))
            .collect()
    }
}

fn read(source: DataSource, asked: &Receiver<()>, send: impl Fn(String, Read) -> bool) {
    let name = source.name.clone();
    let every = if source.is_chat() {
        // Comments come by themselves; this only looks for them.
        Duration::from_millis(500)
    } else {
        Duration::from_secs(source.check_seconds.into())
    };
    let mut reader = Reader::new(source);
    let mut last = None;
    loop {
        if let Some(read) = reader.read() {
            let read = read.map_err(|error| error.to_string());
            if last.as_ref() != Some(&read) {
                last = Some(read.clone());
                if !send(name.clone(), read) {
                    return;
                }
            }
        }
        let asked = if every.is_zero() {
            asked.recv().map_err(|_| RecvTimeoutError::Disconnected)
        } else {
            asked.recv_timeout(every)
        };
        match asked {
            Ok(()) => reader.forget(),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

impl Engine {
    pub(crate) fn read_data(&mut self, name: &str) {
        let mut sources = self.show.data().iter().map(|data| &data.source);
        if let Some(source) = sources.find(|source| source.name == name) {
            self.data.start(source);
        }
    }

    pub(crate) fn receive_data(&mut self) {
        for (name, read) in self.data.finished() {
            let events = self.show.data_read(&name, read);
            self.react(&events);
        }
    }
}
