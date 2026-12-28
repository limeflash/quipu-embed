//! The whole round of an app with one user: recall before the answer, learn after it on a thread of
//! its own, then undo. It needs no model and no database: `cargo run --example assistant`.

use std::{
    error::Error,
    sync::{Arc, mpsc},
    thread,
};

use quipu_embed::{
    Group, Job, LearnInput, Memory, Options, Prepared, Rules,
    testing::{MemoryStore, ScriptedModel},
};

fn main() -> Result<(), Box<dyn Error>> {
    // One thread for what follows an answer, so that no answer waits for the disk.
    let (jobs, queue) = mpsc::channel::<Job>();
    let worker = thread::spawn(move || queue.into_iter().for_each(|job| job()));

    let options = Options {
        rules: Rules {
            remember: "What the person likes to eat and what they cannot eat.".into(),
            groups: vec![Group {
                id: "food".into(),
                about: "food and drinks".into(),
            }],
            fallback: "food".into(),
            ..Rules::default()
        },
        background: Some(Arc::new(move |job| {
            // It fails only when the app is closing. Then numbers are lost, never notes.
            let _ = jobs.send(job);
        })),
        ..Options::default()
    };
    // In an app: its own `Store` over SQLite, and its own call of a model.
    let memory = Memory::new(MemoryStore::new(), options);
    let model = Arc::new(ScriptedModel::new([
        r#"{"said":["I am allergic to nuts"],"changes":[{"do":"add","text":"Allergic to nuts",
            "group":"food","person":"","quote":"I am allergic to nuts"}]}"#,
    ]));

    // At the start, beside everything else: finish the removal of old texts.
    let purging = memory.clone();
    let purge = thread::spawn(move || purging.purge(0));

    let me = memory.user("me")?;
    let message = "I am allergic to nuts. What can I bake?";

    // Before the answer. The block goes into the system text of the assistant.
    let recalled = me.recall(message);
    println!("The assistant knows {} notes", recalled.used.len());

    // Beside the answer. Only what the person wrote to the assistant, never a transcript.
    let (learner, asked) = (me.clone(), Arc::clone(&model));
    let learning = thread::spawn(move || {
        let input = LearnInput {
            message: message.into(),
            from: "conversation-1".into(),
            ..LearnInput::default()
        };
        match learner.prepare_learn(input) {
            // An async app awaits its model here instead. To cancel, it drops the `learning`.
            Prepared::Ask(learning) => {
                let reply = asked.ask(learning.request());
                learning.apply(reply)
            }
            Prepared::Done(result) => result,
        }
    });
    let learned = learning
        .join()
        .map_err(|_| "the learning thread panicked")?;
    if let Some(error) = &learned.error {
        println!("Nothing was learned: {error}");
    }
    for change in &learned.changes {
        println!("Remembered: {}", change.text);
    }

    println!(
        "The next answer gets:\n{}",
        me.recall("And for dinner?").block
    );

    // The person presses "Undo".
    let numbers: Vec<u64> = learned.changes.iter().map(|change| change.n).collect();
    let undone = me.undo(&numbers)?;
    println!(
        "Undone: {}, notes left: {}",
        undone.undone.len(),
        me.notes().list()?.len()
    );

    purge.join().map_err(|_| "the purge panicked")??;
    // The last handles of the memory go, the queue ends, and the thread has done all its jobs.
    drop((me, memory));
    worker.join().map_err(|_| "a job panicked")?;
    Ok(())
}
