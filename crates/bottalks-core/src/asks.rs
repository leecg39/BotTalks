//! What became of a question. A message that wakes agents carries one [`Ask`] per agent, and its
//! number is the number of the question.

use crate::models::{Message, Person, Room, now_ms};
use crate::room_logic::{called, short_name};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ask {
    /// The participant id.
    pub to: String,
    /// When the state last changed (ms).
    pub at: i64,
    /// The outside bot (guest id) that is behind the question.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
    #[serde(flatten)]
    pub state: AskState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum AskState {
    Accepted,
    /// Handed to the agent.
    Working,
    /// Never sent, because the computer of the agent is off. It is given up at `until` (ms).
    Held {
        until: i64,
    },
    /// `n` is the answer.
    Answered {
        n: usize,
    },
    /// The agent had nothing to say.
    Passed,
    /// `n` is the note that says so.
    Failed {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        n: Option<usize>,
        why: String,
    },
}

impl Ask {
    pub fn new(to: String, state: AskState) -> Self {
        Self {
            to,
            at: now_ms(),
            via: None,
            state,
        }
    }

    pub fn is_open(&self) -> bool {
        self.keeps_waiting() || self.is_held()
    }

    pub fn is_held(&self) -> bool {
        self.held_until().is_some()
    }

    pub(crate) fn held_until(&self) -> Option<i64> {
        match self.state {
            AskState::Held { until } => Some(until),
            _ => None,
        }
    }

    /// A held question can take a day, so nobody waits for its answer.
    fn keeps_waiting(&self) -> bool {
        matches!(self.state, AskState::Accepted | AskState::Working)
    }

    /// The message that brought the answer or the failure.
    fn news(&self) -> Option<usize> {
        match self.state {
            AskState::Answered { n } => Some(n),
            AskState::Failed { n, .. } => n,
            _ => None,
        }
    }
}

/// Whom an outside bot can wake.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", content = "to", rename_all = "camelCase")]
pub enum WakePolicy {
    /// Also for a bot that was added before there was a choice.
    #[default]
    All,
    None,
    /// The agents with one of these [`wake_keys`](Person::wake_keys).
    Only(Vec<String>),
}

impl WakePolicy {
    pub(crate) fn allows(&self, person: &Person) -> bool {
        match self {
            Self::All => true,
            Self::None => false,
            Self::Only(keys) => person.wake_keys().iter().any(|key| keys.contains(key)),
        }
    }
}

/// The outside bots whose questions `pid` answers in this turn. There are none when the owner or
/// an agent asked too, because that question alone allows the answer to call anyone.
pub(crate) fn asking_guests(room: &Room, pid: &str) -> Vec<String> {
    let via = |state: AskState| -> Vec<Option<String>> {
        let asks = room.messages.iter().flat_map(|m| &m.asks);
        asks.filter(|a| a.to == pid && a.state == state)
            .map(|a| a.via.clone())
            .collect()
    };
    let mut guests = via(AskState::Working);
    if guests.is_empty() {
        // The agent did not fetch the turn, but these questions started it.
        guests = via(AskState::Accepted);
    }
    let guests: Option<Vec<String>> = guests.into_iter().collect();
    guests.unwrap_or_default()
}

/// Gives the asks that `pick` chooses a new state, and tells whether there were any.
pub(crate) fn set_asks(room: &mut Room, state: &AskState, pick: impl Fn(&Ask) -> bool) -> bool {
    let mut any = false;
    for ask in room.messages.iter_mut().flat_map(|m| &mut m.asks) {
        if pick(ask) {
            ask.state = state.clone();
            ask.at = now_ms();
            any = true;
        }
    }
    any
}

/// The questions of `me`, which are the places of one asking AI in the room.
fn questions<'a>(room: &'a Room, me: &'a [String]) -> impl Iterator<Item = &'a Message> {
    room.messages
        .iter()
        .filter(move |m| !m.asks.is_empty() && is_by(m, me))
}

fn is_by(m: &Message, me: &[String]) -> bool {
    m.by.as_ref().is_some_and(|by| me.contains(by))
}

/// Whether an asking AI that has read up to message `after` can stop waiting. While an agent works
/// on a question of its own, notes and the talk of others do not count.
pub fn done_waiting(room: &Room, me: &[String], after: usize) -> bool {
    let news = |m: &&Message| m.n > after && m.kind != "note" && !is_by(m, me);
    let to_me = |m: &Message| {
        m.kind == "owner"
            || called(room, &m.text)
                .iter()
                .any(|called| me.contains(called))
    };
    room.messages.iter().filter(news).any(to_me)
        || questions(room, me).any(|q| {
            q.asks.iter().any(|a| a.news().is_some_and(|n| n > after))
                || (q.n >= after && !q.asks.iter().any(Ask::keeps_waiting))
        })
        || (!questions(room, me).any(|q| q.asks.iter().any(Ask::keeps_waiting))
            && room.messages.iter().any(|m| news(&m)))
}

/// One line per question of `me` that is open, new, or changed after message `after`, and always
/// the last one: an agent that passes leaves no message.
pub fn question_lines(room: &Room, me: &[String], after: usize) -> Vec<String> {
    let last = questions(room, me).last().map(|q| q.n);
    questions(room, me)
        .filter(|q| {
            q.n >= after
                || Some(q.n) == last
                || q.asks
                    .iter()
                    .any(|a| a.is_open() || a.news().is_some_and(|n| n > after))
        })
        .filter_map(|q| question_line(room, q))
        .collect()
}

/// `질문 #12: 그록 답 도착(#15) · 뮤즈 작업 중`, or nothing for a message that asks nobody.
pub fn question_line(room: &Room, question: &Message) -> Option<String> {
    let states: Vec<String> = question
        .asks
        .iter()
        .map(|ask| {
            let name = room
                .people
                .iter()
                .find(|p| p.id == ask.to)
                .map_or(ask.to.as_str(), |p| short_name(&p.name));
            let state = match &ask.state {
                AskState::Accepted => "접수".to_string(),
                AskState::Working => "작업 중".to_string(),
                AskState::Held { .. } => "보관 중(연결되면 보냄)".to_string(),
                AskState::Answered { n } => format!("답 도착(#{n})"),
                AskState::Passed => "답 없음".to_string(),
                AskState::Failed { n, why } => {
                    let note = n.map(|n| format!("(#{n})")).unwrap_or_default();
                    let why = why.split_whitespace().collect::<Vec<_>>().join(" ");
                    format!("실패{note}: {why}")
                }
            };
            format!("{name} {state}")
        })
        .collect();
    (!states.is_empty()).then(|| format!("질문 #{}: {}", question.n, states.join(" · ")))
}

/// The root that a message says it replies to: `↳ #12 …`.
fn reply_to(m: &Message) -> Option<usize> {
    let (n, _) = m
        .text
        .strip_prefix("↳ #")?
        .split_once(char::is_whitespace)?;
    n.parse().ok()
}

/// What can be passed on as an answer to message `root`: its replies, and what the agents answered
/// to it or to one of its replies. A question that everyone failed is no answer.
pub fn answers(room: &Room, root: usize) -> impl Iterator<Item = &Message> {
    let answered: Vec<usize> = room
        .messages
        .iter()
        .filter(|m| m.n == root || reply_to(m) == Some(root))
        .flat_map(|m| &m.asks)
        .filter_map(|ask| match ask.state {
            AskState::Answered { n } => Some(n),
            _ => None,
        })
        .collect();
    let failed = |m: &Message| {
        let failed = |ask: &Ask| matches!(ask.state, AskState::Failed { .. });
        !m.asks.is_empty() && m.asks.iter().all(failed)
    };
    room.messages.iter().filter(move |m| {
        let answer = answered.contains(&m.n);
        m.kind != "note"
            && match reply_to(m) {
                Some(n) => n == root && (answer || !failed(m)),
                None => answer,
            }
    })
}

#[cfg(test)]
mod tests {
    use super::AskState::*;
    use super::*;
    use crate::error::CoreResult;
    use crate::models::{RemoteRef, parse_room_json};
    use crate::room_logic::*;

    /// 그록 and 뮤즈 take turns; 봇 is an outside AI that only asks.
    fn chat() -> (Room, String, String, String) {
        let member = |name: &str, machine: &str| NewChatMember {
            name: name.to_string(),
            machine: machine.to_string(),
            session_id: None,
            app_id: None,
            bridge: None,
            orca: None,
            remote: None,
            harness: None,
            mux: None,
        };
        let mut room = new_chat(vec![
            member("그록 - 코드", "toolrun"),
            member("뮤즈", "toolrun"),
            member("봇", "tool"),
        ]);
        for p in &mut room.people {
            p.state = "joined".to_string();
        }
        let id = |i: usize| room.people[i].id.clone();
        let (a, b, bot) = (id(0), id(1), id(2));
        (room, a, b, bot)
    }

    /// An answer in a room where no outside bot asks.
    fn chat_say(room: &mut Room, pid: &str, text: &str) -> CoreResult<()> {
        crate::room_logic::chat_say(room, pid, text, |gid| panic!("{gid} did not ask"))
    }

    fn states(room: &Room, n: usize) -> Vec<AskState> {
        let asks = &room.messages[n - 1].asks;
        asks.iter().map(|a| a.state.clone()).collect()
    }

    fn failed(n: impl Into<Option<usize>>, why: &str) -> AskState {
        Failed {
            n: n.into(),
            why: why.to_string(),
        }
    }

    fn active(room: &Room, pid: &str) -> bool {
        room.active.as_ref().unwrap().contains_key(pid)
    }

    /// Fetches the turn, and returns the messages that were handed over.
    fn read(room: &mut Room, pid: &str) -> Vec<String> {
        let turn = chat_wait_for(room, pid, "주인");
        assert_eq!(turn.state, "turn");
        turn.msgs.unwrap().into_iter().map(|m| m.text).collect()
    }

    fn ask(room: &mut Room, bot: &str, text: &str) -> usize {
        chat_post(room, bot, text, WakeMode::Full).unwrap();
        room.messages.len()
    }

    /// The turns of everyone run out.
    fn expire(room: &mut Room) {
        let later = now_ms() + DEFAULT_TURN_MS + 1000;
        assert!(chat_tick(room, later, DEFAULT_JOIN_MS, DEFAULT_TURN_MS));
    }

    #[test]
    fn a_question_is_accepted_worked_on_and_answered() {
        let (mut room, a, b, bot) = chat();
        chat_tell(&mut room, "모두 의견 줘", None, None).unwrap();
        assert_eq!(states(&room, 1), [Accepted, Accepted]);
        read(&mut room, &a);
        assert_eq!(states(&room, 1), [Working, Accepted]);
        chat_say(&mut room, &a, "좋아요. @뮤즈 어때?").unwrap();
        assert_eq!(states(&room, 1), [Answered { n: 2 }, Accepted]);
        assert_eq!(room.messages[1].asks[0].to, b);
        assert_eq!(states(&room, 2), [Accepted]);

        assert_eq!(read(&mut room, &b).len(), 2);
        assert_eq!(states(&room, 2), [Working]);
        chat_pass(&mut room, &b).unwrap();
        assert_eq!(states(&room, 1), [Answered { n: 2 }, Passed]);
        assert_eq!(states(&room, 2), [Passed]);

        assert_eq!(ask(&mut room, &bot, "@그록 하나 더"), 3);
        assert_eq!(states(&room, 3), [Accepted]);
        chat_post(&mut room, &bot, "@그록 혼잣말", WakeMode::None).unwrap();
        assert_eq!(states(&room, 4), []);
    }

    #[test]
    fn a_question_during_a_turn_gets_the_next_turn_even_when_this_one_passes() {
        let (mut room, a, _, bot) = chat();
        ask(&mut room, &bot, "@그록 첫째");
        read(&mut room, &a);
        ask(&mut room, &bot, "@그록 둘째");
        chat_pass(&mut room, &a).unwrap();
        assert_eq!(states(&room, 1), [Passed]);
        assert_eq!(states(&room, 2), [Accepted]);
        assert_eq!(read(&mut room, &a), ["@그록 둘째"]);
        chat_say(&mut room, &a, "답").unwrap();
        assert_eq!(states(&room, 2), [Answered { n: 3 }]);
        assert!(!active(&room, &a));
    }

    #[test]
    fn a_turn_that_read_everything_is_not_followed_by_an_empty_one() {
        let (mut room, a, _, bot) = chat();
        ask(&mut room, &bot, "@그록 첫째");
        ask(&mut room, &bot, "@그록 둘째");
        assert_eq!(read(&mut room, &a).len(), 2);
        chat_say(&mut room, &a, "둘 다 답").unwrap();
        assert_eq!(states(&room, 1), [Answered { n: 3 }]);
        assert_eq!(states(&room, 2), [Answered { n: 3 }]);
        assert!(!active(&room, &a) && room.queue.is_empty());
    }

    #[test]
    fn a_turn_that_ends_unread_does_not_settle_its_question() {
        let (mut room, a, _, bot) = chat();
        ask(&mut room, &bot, "@그록 질문");
        chat_say(&mut room, &a, "먼저 하던 말").unwrap();
        assert_eq!(states(&room, 1), [Accepted]);
        assert_eq!(read(&mut room, &a), ["@그록 질문"]);
    }

    #[test]
    fn a_call_over_the_hop_limit_fails_at_once() {
        let (mut room, a, b, bot) = chat();
        let over = failed(
            None,
            "봇끼리 이어 부르기 한도(6번)를 넘어 보내지 않았습니다",
        );
        chat_tell(&mut room, "@그록 시작", None, None).unwrap();
        for i in 0..=HOPS {
            let (me, other) = if i % 2 == 0 {
                (&a, "뮤즈")
            } else {
                (&b, "그록")
            };
            read(&mut room, me);
            chat_say(&mut room, me, &format!("@{other} 받아")).unwrap();
        }
        let last = HOPS as usize + 2;
        assert_eq!(states(&room, last - 1), [Answered { n: last }]);
        assert_eq!(states(&room, last), std::slice::from_ref(&over));
        let all = guest("pickle", WakePolicy::All);
        chat_post(&mut room, &bot, "@그록 @뮤즈 너희도", all).unwrap();
        assert_eq!(
            states(&room, room.messages.len()),
            [over.clone(), over],
            "an outside bot has the same limit"
        );
        assert!(!active(&room, &a) && !active(&room, &b));
    }

    #[test]
    fn a_failed_turn_leaves_a_note_and_goes_on_with_the_next_question() {
        let (mut room, a, _, bot) = chat();
        ask(&mut room, &bot, "@그록 첫째");
        read(&mut room, &a);
        ask(&mut room, &bot, "@그록 둘째");
        chat_fail(&mut room, &a, "연결이 끊겼습니다").unwrap();
        let note = &room.messages[2];
        assert_eq!((note.kind.as_str(), note.from.as_str()), ("note", "안내"));
        assert_eq!(note.text, "그록 - 코드: 연결이 끊겼습니다");
        assert_eq!(states(&room, 1), [failed(3, "연결이 끊겼습니다")]);
        assert_eq!(room.people[0].error.as_deref(), Some("연결이 끊겼습니다"));

        assert_eq!(read(&mut room, &a), ["@그록 둘째"], "never sent twice");
        assert_eq!(room.people[0].error, None, "it works again");
        chat_say(&mut room, &a, "답").unwrap();
        assert_eq!(states(&room, 2), [Answered { n: 4 }]);
        assert!(chat_fail(&mut room, &a, "차례 없음").is_err());

        ask(&mut room, &bot, "@그록 셋째");
        chat_fail(&mut room, &a, &"가".repeat(MAX_MSG_LEN)).unwrap();
        assert!(room.messages.last().unwrap().text.chars().count() < 600);
    }

    #[test]
    fn a_lost_turn_fails_and_only_its_own_question_takes_a_late_answer() {
        let (mut room, a, _, bot) = chat();
        ask(&mut room, &bot, "@그록 첫째");
        read(&mut room, &a);
        expire(&mut room);
        assert_eq!(room.messages[1].text, "그록 - 코드 답이 없어 건너뜀");
        let first = failed(2, "차례에 답이 없음");
        assert_eq!(states(&room, 1), std::slice::from_ref(&first));

        ask(&mut room, &bot, "@그록 둘째");
        assert_eq!(read(&mut room, &a), ["@그록 둘째"], "never sent twice");
        chat_late(&mut room, &a, "차례 중에 하는 말").unwrap();
        assert_eq!(states(&room, 3), [Working]);
        expire(&mut room);
        chat_late(&mut room, &a, "늦은 답").unwrap();
        assert_eq!(states(&room, 3), [Answered { n: 6 }]);
        assert_eq!(states(&room, 1), [first]);
        assert_eq!(room.messages[5].kind, "talk");
        chat_late(&mut room, &a, "그냥 하는 말").unwrap();
        assert_eq!(states(&room, 3), [Answered { n: 6 }]);
    }

    #[test]
    fn a_lost_turn_goes_on_with_the_next_question_only_when_the_agent_reads() {
        let (mut room, a, _, bot) = chat();
        ask(&mut room, &bot, "@그록 첫째");
        read(&mut room, &a);
        ask(&mut room, &bot, "@그록 둘째");
        expire(&mut room);
        assert_eq!(states(&room, 2), [Accepted]);
        assert!(active(&room, &a));

        // Nobody fetches this turn.
        ask(&mut room, &bot, "@그록 셋째");
        expire(&mut room);
        let lost = failed(5, "차례에 답이 없음");
        assert_eq!(states(&room, 2), std::slice::from_ref(&lost));
        assert_eq!(states(&room, 4), std::slice::from_ref(&lost));
        assert!(!active(&room, &a) && room.queue.is_empty());
        chat_late(&mut room, &a, "읽지 않은 질문의 답이 아닌 말").unwrap();
        assert_eq!(states(&room, 4), [lost]);
    }

    #[test]
    fn a_turn_with_a_running_job_does_not_expire() {
        let (mut room, a, b, _) = chat();
        chat_tell(&mut room, "모두", None, None).unwrap();
        read(&mut room, &a);
        read(&mut room, &b);
        room.people[0].pushed_at = room.active.as_ref().unwrap().get(&a).copied();
        chat_progress(&mut room, &b, "뮤즈가 아직 생각 중입니다").unwrap();
        assert_eq!(room.messages[1].kind, "note");
        let minutes = |m: i64| now_ms() + m * 60_000;
        assert!(!chat_tick(
            &mut room,
            minutes(20),
            DEFAULT_JOIN_MS,
            DEFAULT_TURN_MS
        ));
        assert_eq!(states(&room, 1), [Working, Working]);
        assert!(chat_tick(
            &mut room,
            minutes(31),
            DEFAULT_JOIN_MS,
            DEFAULT_TURN_MS
        ));
        assert_eq!(
            states(&room, 1),
            [Working, failed(3, "차례에 답이 없음")],
            "a program can die, a job of the server always ends"
        );
        chat_say(&mut room, &a, "답").unwrap();
        assert_eq!(room.people[0].pushed_at, None);
        assert!(chat_progress(&mut room, &a, "아직").is_err());
    }

    #[test]
    fn an_agent_that_never_joins_leaves_or_loses_its_room_fails_its_questions() {
        let (mut room, a, b, _) = chat();
        room.people[0].state = "invited".to_string();
        chat_tell(&mut room, "모두", None, None).unwrap();
        chat_tick(&mut room, now_ms() + 2000, 1000, DEFAULT_TURN_MS);
        let absent = failed(2, "초대에 답이 없음");
        assert_eq!(states(&room, 1), [absent.clone(), Accepted]);

        read(&mut room, &b);
        chat_tell(&mut room, "@뮤즈 하나 더", None, None).unwrap();
        chat_leave(&mut room, &b, "나감");
        assert_eq!(states(&room, 1), [absent, failed(4, "나감")]);
        assert_eq!(states(&room, 3), [failed(4, "나감")]);
        assert!(!active(&room, &b) && room.queue.is_empty());

        room.people[0].state = "joined".to_string();
        chat_tell(&mut room, "@그록 다시", None, None).unwrap();
        read(&mut room, &a);
        chat_tell(&mut room, "@그록 또", None, None).unwrap();
        finish_room(&mut room, Some("주최자가 회의를 끝냈습니다."));
        let ended = failed(7, "주최자가 회의를 끝냈습니다.");
        assert_eq!(states(&room, 5), std::slice::from_ref(&ended));
        assert_eq!(states(&room, 6), [ended]);
        assert!(room.queue.is_empty());
    }

    const DAY: i64 = 24 * 3_600_000;
    const HOLD_NOTE: &str = "그록 - 코드: 컴퓨터가 꺼져 있거나 연결되지 않아 질문을 보관합니다. 24시간 안에 연결되면 한 번 보냅니다.";

    /// The computer of the agent that has the turn is off.
    fn hold(room: &mut Room, pid: &str) {
        chat_hold(room, pid, "연결 안 됨", DAY, now_ms()).unwrap();
    }

    fn held(room: &Room, n: usize) -> AskState {
        let until = room.messages[n - 1].at + DAY;
        Held { until }
    }

    fn expired(n: usize) -> AskState {
        failed(n, "보관 기한(24시간)이 지나 보내지 않았습니다")
    }

    fn notes(room: &Room) -> Vec<&str> {
        let notes = room.messages.iter().filter(|m| m.kind == "note");
        notes.map(|m| m.text.as_str()).collect()
    }

    #[test]
    fn a_held_question_is_handed_over_once_with_the_ones_that_came_later() {
        let (mut room, a, _, bot) = chat();
        ask(&mut room, &bot, "@그록 첫째");
        read(&mut room, &a);
        ask(&mut room, &bot, "@그록 시도 중에 온 것");
        hold(&mut room, &a);
        assert_eq!(states(&room, 1), [held(&room, 1)]);
        assert_eq!(states(&room, 2), [held(&room, 2)]);
        assert_eq!(notes(&room), [HOLD_NOTE]);
        assert_eq!(room.people[0].error, None);
        assert!(!active(&room, &a) && room.queue.is_empty());
        assert!(!chat_tick(
            &mut room,
            now_ms(),
            DEFAULT_JOIN_MS,
            DEFAULT_TURN_MS
        ));
        assert!(chat_hold(&mut room, &a, "연결 안 됨", DAY, now_ms()).is_err());

        // A new question tries at once, and there is no second note for the same thing.
        ask(&mut room, &bot, "@그록 둘째");
        assert_eq!(
            read(&mut room, &a),
            ["@그록 첫째", "@그록 시도 중에 온 것", "@그록 둘째"]
        );
        assert_eq!(states(&room, 1), [Working]);
        hold(&mut room, &a);
        assert_eq!(states(&room, 4), [held(&room, 4)]);
        assert_eq!(notes(&room), [HOLD_NOTE]);

        // The computer is back.
        assert!(chat_release(&mut room, &a));
        assert_eq!(states(&room, 1), [Accepted]);
        assert!(!chat_release(&mut room, &a), "nothing is held any more");
        assert_eq!(read(&mut room, &a).len(), 3);
        chat_say(&mut room, &a, "모두에 답").unwrap();
        for n in [1, 2, 4] {
            assert_eq!(states(&room, n), [Answered { n: 5 }]);
        }
        assert!(!active(&room, &a) && room.queue.is_empty());

        ask(&mut room, &bot, "@그록 다음");
        assert_eq!(read(&mut room, &a), ["@그록 다음"], "never sent twice");
        hold(&mut room, &a);
        assert_eq!(notes(&room).len(), 2, "this one is told again");
    }

    #[test]
    fn without_a_hold_time_or_a_question_an_unreachable_computer_fails_the_turn() {
        let (mut room, a, _, bot) = chat();
        ask(&mut room, &bot, "@그록 질문");
        read(&mut room, &a);
        chat_hold(&mut room, &a, "연결 안 됨", 0, now_ms()).unwrap();
        assert_eq!(states(&room, 1), [failed(2, "연결 안 됨")]);

        chat_tell(&mut room, "@그록 예전 글", None, None).unwrap();
        room.messages[2].asks.clear(); // From a version without asks.
        read(&mut room, &a);
        hold(&mut room, &a);
        assert_eq!(room.messages[3].text, "그록 - 코드: 연결 안 됨");
        assert!(!active(&room, &a));
    }

    #[test]
    fn a_held_question_expires_with_one_note_and_a_running_one_never() {
        let (mut room, a, b, _) = chat();
        chat_tell(&mut room, "모두 첫째", None, None).unwrap();
        chat_tell(&mut room, "모두 둘째", None, None).unwrap();
        for pid in [&a, &b] {
            read(&mut room, pid);
        }
        hold(&mut room, &a);
        let later = now_ms() + DAY;
        assert!(!chat_expire_held(&mut room, now_ms()));
        assert!(chat_expire_held(&mut room, later));
        assert_eq!(states(&room, 1), [expired(4), Working]);
        assert_eq!(states(&room, 2), [expired(4), Working]);
        assert_eq!(
            room.messages[3].text,
            "그록 - 코드: 보관 기한(24시간)이 지나 보내지 않았습니다"
        );
        assert!(!chat_expire_held(&mut room, later));

        // The time ran out during the last attempt.
        hold(&mut room, &b);
        assert!(chat_release(&mut room, &b));
        assert!(!chat_expire_held(&mut room, later), "it is on its way");
        read(&mut room, &b);
        assert!(!chat_expire_held(&mut room, later), "it is at work");
        chat_hold(&mut room, &b, "연결 안 됨", DAY, later).unwrap();
        assert_eq!(states(&room, 2), [expired(4), expired(6)]);
        assert_eq!(room.messages.len(), 6, "no note about holding it");
    }

    #[test]
    fn only_a_held_question_can_be_cancelled_and_it_is_never_handed_over() {
        let (mut room, a, _, bot) = chat();
        ask(&mut room, &bot, "@그록 취소할 것");
        assert_eq!(chat_cancel_held(&mut room, 1, &a).unwrap_err().status, 409);
        read(&mut room, &a);
        assert_eq!(chat_cancel_held(&mut room, 1, &a).unwrap_err().status, 409);
        ask(&mut room, &bot, "@그록 남길 것");
        hold(&mut room, &a);
        chat_cancel_held(&mut room, 1, &a).unwrap();
        let cancelled = failed(None, "보관을 취소했습니다");
        assert_eq!(states(&room, 1), std::slice::from_ref(&cancelled));
        assert_eq!(chat_cancel_held(&mut room, 1, &a).unwrap_err().status, 409);
        assert_eq!(
            chat_cancel_held(&mut room, 1, &bot).unwrap_err().status,
            404
        );
        assert_eq!(chat_cancel_held(&mut room, 9, &a).unwrap_err().status, 404);

        assert!(chat_release(&mut room, &a));
        assert_eq!(chat_cancel_held(&mut room, 2, &a).unwrap_err().status, 409);
        assert_eq!(read(&mut room, &a), ["@그록 남길 것"]);
        chat_say(&mut room, &a, "답").unwrap();
        assert_eq!(states(&room, 1), [cancelled]);
        assert_eq!(states(&room, 2), [Answered { n: 4 }]);
    }

    #[test]
    fn leaving_or_ending_the_room_fails_a_held_question() {
        let (mut room, a, b, _) = chat();
        chat_tell(&mut room, "모두", None, None).unwrap();
        for pid in [&a, &b] {
            read(&mut room, pid);
            hold(&mut room, pid);
        }
        chat_leave(&mut room, &a, "내보냄");
        assert_eq!(states(&room, 1), [failed(4, "내보냄"), held(&room, 1)]);
        assert!(!chat_release(&mut room, &a));
        finish_room(&mut room, Some("끝"));
        assert_eq!(states(&room, 1), [failed(4, "내보냄"), failed(5, "끝")]);
        assert!(!chat_expire_held(&mut room, now_ms() + DAY));
    }

    #[test]
    fn a_held_question_keeps_nobody_waiting_until_its_answer_comes() {
        let (mut room, a, b, bot) = chat();
        let me = std::slice::from_ref(&bot);
        let q = ask(&mut room, &bot, "@그록 @뮤즈 의견");
        read(&mut room, &a);
        read(&mut room, &b);
        hold(&mut room, &a);
        assert!(!done_waiting(&room, me, q), "the other one still works");
        chat_pass(&mut room, &b).unwrap();
        assert!(done_waiting(&room, me, q));
        let line = "질문 #1: 그록 보관 중(연결되면 보냄) · 뮤즈 답 없음";
        assert_eq!(question_lines(&room, me, 2), [line]);
        assert!(!done_waiting(&room, me, 2), "there is nothing new");

        chat_release(&mut room, &a);
        read(&mut room, &a);
        chat_say(&mut room, &a, "이제 켜졌습니다").unwrap();
        assert!(done_waiting(&room, me, 2));
        assert_eq!(
            question_lines(&room, me, 2),
            ["질문 #1: 그록 답 도착(#3) · 뮤즈 답 없음"]
        );
    }

    fn guest(gid: &str, may: WakePolicy) -> WakeMode {
        let gid = gid.to_string();
        WakeMode::Guest { gid, may }
    }

    fn only(key: &str) -> WakePolicy {
        WakePolicy::Only(vec![key.to_string()])
    }

    fn refused() -> AskState {
        failed(
            None,
            "외부 봇이 부를 수 없는 상대입니다. 설정에서 바꿀 수 있습니다",
        )
    }

    /// 그록 and 뮤즈 can be told apart by their session.
    fn chat_with_sessions() -> (Room, String, String, String) {
        let (mut room, a, b, bot) = chat();
        room.people[0].session_id = Some("s-grok".to_string());
        room.people[1].session_id = Some("s-muse".to_string());
        (room, a, b, bot)
    }

    fn via(room: &Room, n: usize) -> Vec<Option<&str>> {
        let asks = &room.messages[n - 1].asks;
        asks.iter().map(|a| a.via.as_deref()).collect()
    }

    #[test]
    fn an_outside_bot_wakes_only_whom_it_may_call() {
        let (mut room, a, b, bot) = chat_with_sessions();
        let mut say = |text: &str, may: WakePolicy| {
            chat_post(&mut room, &bot, text, guest("dots", may)).unwrap();
            let n = room.messages.len();
            assert_eq!(room.messages[n - 1].text, text, "the message is posted");
            assert!(via(&room, n).iter().all(|via| *via == Some("dots")));
            (states(&room, n), room.hops)
        };
        assert_eq!(say("@그록 하나", WakePolicy::All), (vec![Accepted], 1));
        assert_eq!(say("@그록 둘", WakePolicy::None), (vec![refused()], 1));
        assert_eq!(say("@그록 셋", only("s-muse")), (vec![refused()], 1));
        assert_eq!(say("@그록 넷", only("s-grok")), (vec![Accepted], 2));
        let everyone = say("@모두 의견", only("s-muse"));
        assert_eq!(everyone, (vec![refused(), Accepted], 3));
        assert_eq!(say("그냥 하는 말", WakePolicy::None), (vec![], 3));
        assert_eq!(room.messages[4].asks[1].to, b);
        assert_eq!(
            read(&mut room, &a),
            ["@그록 하나", "@그록 넷", "그냥 하는 말"],
            "what was refused is never handed over"
        );
    }

    #[test]
    fn an_agent_without_a_session_is_named_by_its_computer() {
        let (mut room, ..) = chat();
        let p = &mut room.people[0];
        p.harness = Some("codex".to_string());
        assert!(only("toolrun:codex").allows(p));
        assert!(!only("toolrun:claude").allows(p) && !only("toolrun").allows(p));
        p.machine = "server".to_string();
        let agent_id = Some("a1".to_string());
        p.remote = Some(RemoteRef {
            kind: "openbot".to_string(),
            agent_id,
            tool: None,
        });
        assert!(only("server:a1").allows(p) && !only("server:codex").allows(p));
        p.session_id = Some("s1".to_string());
        p.app_id = Some("local_1".to_string());
        assert!(only("s1").allows(p) && only("local_1").allows(p));
        assert!(!only("server:a1").allows(p));
    }

    #[test]
    fn an_answer_to_an_outside_bot_has_the_limit_that_the_bot_has_now() {
        let (mut room, a, b, bot) = chat_with_sessions();
        let mut answer = |may: WakePolicy| {
            let first = guest("dots", only("s-grok"));
            chat_post(&mut room, &bot, "@그록 뮤즈에게 물어봐", first).unwrap();
            read(&mut room, &a);
            crate::room_logic::chat_say(&mut room, &a, "@뮤즈 해 줘", |gid| {
                assert_eq!(gid, "dots");
                may.clone()
            })
            .unwrap();
            let n = room.messages.len();
            assert_eq!(via(&room, n), [Some("dots")]);
            states(&room, n)
        };
        assert_eq!(answer(only("s-grok")), [refused()]);
        assert_eq!(answer(WakePolicy::None), [refused()]);
        assert_eq!(answer(only("s-muse")), [Accepted]);

        // The limit goes on to the next answer.
        read(&mut room, &b);
        let text = "@그록 네가 해";
        crate::room_logic::chat_say(&mut room, &b, text, |_| WakePolicy::None).unwrap();
        let n = room.messages.len();
        assert_eq!(
            (states(&room, n), via(&room, n)),
            (vec![refused()], vec![Some("dots")])
        );

        // Also when the agent answers without fetching its turn.
        let first = guest("dots", WakePolicy::All);
        chat_post(&mut room, &bot, "@그록 또", first).unwrap();
        let text = "@뮤즈 해 줘";
        crate::room_logic::chat_say(&mut room, &a, text, |_| WakePolicy::None).unwrap();
        assert_eq!(states(&room, room.messages.len()), [refused()]);
    }

    #[test]
    fn whoever_may_call_an_agent_counts_when_one_answer_goes_to_many() {
        let (mut room, a, _, bot) = chat_with_sessions();
        let may = |gid: &str| match gid {
            "grok" => only("s-muse"),
            _ => WakePolicy::None,
        };
        let mut answer = |before: &dyn Fn(&mut Room)| {
            for gid in ["dots", "grok"] {
                chat_post(&mut room, &bot, "@그록 질문", guest(gid, WakePolicy::All)).unwrap();
            }
            before(&mut room);
            read(&mut room, &a);
            crate::room_logic::chat_say(&mut room, &a, "@뮤즈 봐줘", may).unwrap();
            let n = room.messages.len();
            room.hops = 0;
            let ask = room.messages[n - 1].asks[0].clone();
            (ask.state, ask.via)
        };
        assert_eq!(answer(&|_| {}), (Accepted, Some("grok".to_string())));
        let owner = |room: &mut Room| chat_tell(room, "@그록 나도", None, None).unwrap();
        assert_eq!(answer(&owner), (Accepted, None));
    }

    #[test]
    fn holding_cancelling_and_a_late_answer_keep_the_outside_bot() {
        let (mut room, a, _, bot) = chat_with_sessions();
        for text in ["@그록 하나", "@그록 둘"] {
            chat_post(&mut room, &bot, text, guest("dots", WakePolicy::All)).unwrap();
        }
        read(&mut room, &a);
        hold(&mut room, &a);
        chat_cancel_held(&mut room, 1, &a).unwrap();
        assert!(chat_release(&mut room, &a));
        read(&mut room, &a);
        expire(&mut room);
        chat_late(&mut room, &a, "늦은 답").unwrap();
        let n = room.messages.len();
        assert_eq!(states(&room, 2), [Answered { n }]);
        assert_eq!([via(&room, 1), via(&room, 2)], [[Some("dots")]; 2]);

        let saved = serde_json::to_value(&room).unwrap();
        assert_eq!(saved["messages"][1]["asks"][0]["via"], "dots");
        chat_tell(&mut room, "@그록 주인의 질문", None, None).unwrap();
        let ask = &room.messages.last().unwrap().asks[0];
        assert!(serde_json::to_value(ask).unwrap().get("via").is_none());
    }

    #[test]
    fn a_policy_is_saved_as_its_mode_and_the_agents() {
        use serde_json::json;
        for (policy, saved) in [
            (WakePolicy::All, json!({ "mode": "all" })),
            (WakePolicy::None, json!({ "mode": "none" })),
            (only("s1"), json!({ "mode": "only", "to": ["s1"] })),
        ] {
            assert_eq!(serde_json::to_value(&policy).unwrap(), saved);
            assert_eq!(serde_json::from_value::<WakePolicy>(saved).unwrap(), policy);
        }
    }

    #[test]
    fn answers_are_the_replies_and_what_agents_answered_in_the_thread() {
        let (mut room, a, b, bot) = chat();
        let numbers =
            |room: &Room, root: usize| -> Vec<usize> { answers(room, root).map(|m| m.n).collect() };
        chat_tell(&mut room, "@그록 설계해 줘", None, None).unwrap();
        ask(&mut room, &bot, "@뮤즈 다른 이야기");
        read(&mut room, &a);
        chat_progress(&mut room, &a, "그록이 아직 생각 중입니다").unwrap();
        assert!(numbers(&room, 1).is_empty(), "nobody answered yet");
        chat_say(&mut room, &a, "A안이 좋습니다. @뮤즈 봐줘").unwrap();
        read(&mut room, &b);
        chat_fail(&mut room, &b, "오류").unwrap();
        assert_eq!(numbers(&room, 1), [4], "its own question failed later");
        assert!(numbers(&room, 2).is_empty(), "a failure is no answer");

        chat_tell(&mut room, "↳ #1 @그록 자세히", None, None).unwrap();
        read(&mut room, &a);
        chat_say(&mut room, &a, "자세한 답").unwrap();
        chat_tell(&mut room, "↳ #1 @뮤즈 너는?", None, None).unwrap();
        read(&mut room, &b);
        chat_fail(&mut room, &b, "오류").unwrap();
        chat_post(&mut room, &bot, "↳ #1 결정: A안", WakeMode::None).unwrap();
        chat_post(&mut room, &bot, "↳ #12 다른 글의 답", WakeMode::None).unwrap();
        chat_post(&mut room, &bot, "그냥 하는 말", WakeMode::None).unwrap();
        assert_eq!(numbers(&room, 1), [4, 6, 7, 10]);

        // One turn answers two threads, and says which one it is about.
        chat_tell(&mut room, "↳ #1 @그록 하나", None, None).unwrap();
        chat_tell(&mut room, "↳ #2 @그록 둘", None, None).unwrap();
        read(&mut room, &a);
        chat_say(&mut room, &a, "↳ #2 둘째의 답").unwrap();
        assert_eq!(numbers(&room, 1), [4, 6, 7, 10, 13]);
        assert_eq!(numbers(&room, 2), [14, 15]);
    }

    #[test]
    fn rooms_load_with_and_without_asks() {
        let (mut room, a, b, _) = chat();
        chat_tell(&mut room, "@그록 @뮤즈 @봇 봐줘", None, None).unwrap();
        read(&mut room, &b);
        chat_fail(&mut room, &b, "오류").unwrap();
        read(&mut room, &a);
        hold(&mut room, &a);
        let saved = serde_json::to_value(&room).unwrap();
        let asks = &saved["messages"][0]["asks"];
        assert_eq!(asks.as_array().unwrap().len(), 2);
        assert_eq!(asks[0]["state"], "held");
        assert_eq!(asks[0]["until"], room.messages[0].at + DAY);
        assert_eq!(asks[1]["state"], "failed");
        assert_eq!(
            (&asks[1]["n"], &asks[1]["why"]),
            (&2.into(), &"오류".into())
        );
        assert!(saved["messages"][1].get("asks").is_none());
        let again = parse_room_json(&saved.to_string()).unwrap();
        assert_eq!(again.messages[0].asks, room.messages[0].asks);

        let old = r#"{"id":"r1","kind":"chat","queue":["p1"],"active":{"p1":1},
            "people":[{"id":"p1","name":"그록","machine":"toolrun","state":"joined"}],
            "messages":[{"n":1,"from":"주최자","kind":"owner","text":"안녕","at":1}]}"#;
        let mut old = parse_room_json(old).unwrap();
        assert_eq!(old.messages[0].asks, []);
        assert_eq!(read(&mut old, "p1"), ["안녕"]);
        chat_say(&mut old, "p1", "네").unwrap();
        assert!(!active(&old, "p1") && old.queue.is_empty());
    }

    #[test]
    fn an_open_question_waits_for_its_own_answer_only() {
        let (mut room, a, b, bot) = chat();
        let me = std::slice::from_ref(&bot);
        let q = ask(&mut room, &bot, "@그록 @뮤즈 의견");
        assert!(!done_waiting(&room, me, q));
        assert_eq!(
            question_lines(&room, me, q),
            ["질문 #1: 그록 접수 · 뮤즈 접수"]
        );
        read(&mut room, &a);
        read(&mut room, &b);
        chat_progress(&mut room, &a, "그록이 아직 생각 중입니다").unwrap();
        chat_late(&mut room, &b, "다른 이야기").unwrap();
        assert!(!done_waiting(&room, me, q), "a note and unrelated talk");

        chat_say(&mut room, &a, "그록의 답").unwrap();
        assert!(done_waiting(&room, me, q), "one agent answered");
        let line = "질문 #1: 그록 답 도착(#4) · 뮤즈 작업 중";
        assert_eq!(question_lines(&room, me, q), [line]);
        assert!(!done_waiting(&room, me, 4), "the other one still works");
        chat_fail(&mut room, &b, "연결이\n끊김").unwrap();
        assert!(done_waiting(&room, me, 4), "a failure ends the wait");
        assert!(!done_waiting(&room, me, 5), "but only once");
        assert_eq!(
            question_lines(&room, me, 5),
            ["질문 #1: 그록 답 도착(#4) · 뮤즈 실패(#5): 연결이 끊김"]
        );
    }

    #[test]
    fn the_owner_a_call_and_a_settled_question_end_the_wait() {
        let (mut room, a, b, bot) = chat();
        let me = std::slice::from_ref(&bot);
        let q = ask(&mut room, &bot, "@그록 의견");
        read(&mut room, &a);
        chat_late(&mut room, &b, "@봇 이것도 봐줘").unwrap();
        assert!(done_waiting(&room, me, q), "a call by name");
        assert!(!done_waiting(&room, me, 2));
        chat_tell(&mut room, "@뮤즈 잠깐", None, None).unwrap();
        assert!(done_waiting(&room, me, 2), "an owner message");
        assert!(!done_waiting(&room, me, 3));

        chat_pass(&mut room, &a).unwrap();
        assert!(done_waiting(&room, me, q), "nobody has to answer any more");
        assert!(!done_waiting(&room, me, 3), "there is nothing new");
        assert_eq!(question_lines(&room, me, 3), ["질문 #1: 그록 답 없음"]);
        read(&mut room, &b);
        chat_say(&mut room, &b, "주인에게 하는 답").unwrap();
        assert!(done_waiting(&room, me, 3), "any talk without a question");
        assert!(done_waiting(&room, &[], 3), "or for one who never asked");
    }
}
