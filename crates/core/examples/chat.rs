//! Talks to several assistants in one conversation, to check the engines without the interface:
//! `chat FOLDER PROVIDER[:MODEL[@CONTEXT]]=QUESTION ...`. Every permission is granted.

use std::sync::{Arc, mpsc};

use llmdesk_core::chat::{Answer, Ask, Choice, Conversation, Item, Message, Provider, State};

fn main() {
    let mut args = std::env::args().skip(1);
    let cwd = args.next().expect("a folder").into();
    let (tx, wake) = mpsc::channel();
    let mut chat = Conversation::new(cwd, Choice::default(), Arc::new(move || _ = tx.send(())));
    for turn in args {
        let (who, question) = turn.split_once('=').expect("who=question");
        let (provider, model) = who.split_once(':').map_or((who, None), |(p, m)| (p, Some(m)));
        let (model, context) = match model.and_then(|model| model.split_once('@')) {
            Some((model, context)) => (Some(model), context.parse().ok()),
            None => (model, None),
        };
        chat.meta.choice = Choice {
            provider: match provider {
                "claude" => Provider::Claude,
                "gemini" => Provider::Antigravity,
                _ => Provider::Local,
            },
            model: model.map(str::to_owned),
            tools_context: context,
            ..Choice::default()
        };
        let from = chat.items.len();
        chat.send(Message { text: question.into(), files: Vec::new() });
        while chat.state() != State::Idle {
            let _ = wake.recv();
            chat.poll();
            for request in chat.requests.clone() {
                println!("  asks: {:?}", request.ask);
                if let Ask::Permission { options, .. } = &request.ask {
                    chat.answer(&request.id, Answer::Permission(options[0].id.clone()));
                }
            }
        }
        for item in &chat.items[from..] {
            match item {
                Item::Tool(call) => {
                    let diff = call.diff.as_ref().map(|diff| &diff.path);
                    println!("  step: {} {} {:?} {diff:?}", call.verb, call.detail, call.outcome);
                }
                other => println!("  {other:?}"),
            }
        }
        println!("  context {:?}, sessions {:?}", chat.context, chat.sessions().collect::<Vec<_>>());
    }
    println!("title: {}", chat.meta.title);
}
