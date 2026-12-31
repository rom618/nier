#[test]
fn the_auto_items_prompt_is_byte_identical_to_the_frozen_copy() {
    let reply = "I fixed the bug {list} {reply}.\n\nDo you want me to **deploy**? A) yes, B) no.\nYou still have to tell Robin.";
    let open = vec![(93, "later".to_string(), "Renew the certificate".to_string()), (94, "question".to_string(), "What {topic}?".to_string())];
    let p = nier::services::auto_items::prompt(reply, &open, "web-shop {max_items}");
    assert_eq!(p, include_str!("fixtures/auto_items_prompt.txt"));
}

// The start texts were proven identical when the habits became rules. Since then they changed on purpose: the "Show before asking" habit added
// its sentence to both copies, then the routing rules of Chat changed them, and the line saying which rule wins was added at the top.
#[cfg(unix)]
#[test]
fn the_linux_worker_texts_are_byte_identical_to_the_frozen_copy() {
    use nier::services::bootstrap::{layout_paragraph, tool_notes};
    let text = format!("{}\n{}\n{}\n", layout_paragraph("/t/topics/12", "/c/scratch/12", "/c/repos"), tool_notes(true), tool_notes(false));
    assert_eq!(text, include_str!("fixtures/bootstrap_texts.txt"));
}

#[cfg(unix)]
#[test]
fn the_start_messages_are_byte_identical_to_the_frozen_copy() {
    use nier::services::bootstrap::{ChatTopic, HandoffState, TaskTool, TopicBlock, build};
    let topic = TopicBlock { name: "garden".into(), id: 12, folder: "/t/topics/12".into(), scratch: "/c/scratch/12".into(), repos: "/c/repos".into(), notes: Some("Metric units.".into()), tasks: TaskTool::Graph, ..Default::default() };
    let steps = TopicBlock { tasks: TaskTool::Steps, ..topic.clone() };
    let chat = TopicBlock { tasks: TaskTool::None, chat_topics: Some(vec![ChatTopic { id: 4, name: "photos".into(), ..Default::default() }]), ..topic.clone() };
    let text: String = [(&topic, true), (&steps, false), (&chat, true)].iter().map(|(t, search)| format!("{}\n=====\n", build(t, &HandoffState::Missing, &[], *search))).collect();
    assert_eq!(text, include_str!("fixtures/start_messages.txt"));
}
