//! One option of the question on screen, named by its number or its own words: how 总管
//! answers a question that takes no text, once the user agreed.
use super::*;

/// The key and the words of the option `said` names. None: there are no options to pick from.
/// Approvals, plans and forms are not questions, and are the user's own.
pub(in crate::host) fn option(
    host: &Host,
    id: &str,
    said: &str,
) -> io::Result<Option<(String, String)>> {
    let asks = host.screen_waits.get(id).filter(|seen| {
        seen.waiting()
            && !seen.blocks_chat_input()
            && !seen.display_only()
            && !crate::screen_plan::is_plan(seen)
    });
    let labels = asks.map(numbered_choices).unwrap_or_default();
    if labels.is_empty() {
        return Ok(None);
    }
    named(&labels, said)
        .map(|n| Some((n.to_string(), labels[n - 1].clone())))
        .ok_or_else(|| {
            let options: Vec<_> = (labels.iter().enumerate())
                .map(|(i, label)| format!("{} {label}", i + 1))
                .collect();
            io::Error::other(t!(
                "它给的是选项，要回的话得是其中一个，原样写上或只写编号：{options}",
                options = options.join(" / ")
            ))
        })
}

fn named(labels: &[String], said: &str) -> Option<usize> {
    let said = said.trim();
    let same = |label: &String, words: &str| label.trim().eq_ignore_ascii_case(words.trim());
    if let Some(i) = labels.iter().position(|label| same(label, said)) {
        return Some(i + 1);
    }
    let digits = said.chars().take_while(char::is_ascii_digit).count();
    let n: usize = said[..digits].parse().ok()?;
    let label = labels.get(n.checked_sub(1)?)?;
    let rest = said[digits..].trim_start_matches(['.', '、', ')', ' ']);
    (rest.is_empty() || same(label, rest)).then_some(n)
}

/// Presses it while the same question still offers the same words under that number.
pub(in crate::host) fn press_option(
    shared: &Shared,
    id: &str,
    key: &str,
    label: &str,
) -> io::Result<()> {
    let (target, instance) = {
        let host = lock(shared)?;
        if option(&host, id, label)? != Some((key.into(), label.into())) {
            return Err(changed());
        }
        let target = host.approval_target(id).ok_or_else(changed)?;
        (target, host.wait_instance(id).ok_or_else(changed)?)
    };
    press(shared, id.into(), target, instance, key.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A real question gives its options; an approval and a plan have numbers too, and are
    /// nobody's to pick but the user's.
    #[test]
    fn an_approval_or_a_plan_has_nothing_to_pick() {
        let (mut host, root) = crate::host::tests::fixture();
        let mut picks = |screen: &str, said: &str| {
            let rules = crate::screen_rules::default_rules();
            let seen = crate::screen_rules::explain(rules, screen);
            assert!(seen.waiting(), "{screen}");
            host.screen_waits.insert("one".into(), seen);
            option(&host, "one", said).map_err(|e| e.to_string())
        };
        let question = include_str!("../../../tests/fixtures/screens/claude/choice-deploy.txt");
        assert_eq!(
            picks(question, "production"),
            Ok(Some(("2".into(), "production".into())))
        );
        let refused = picks(question, "两个都行").unwrap_err();
        assert!(refused.contains("1 staging / 2 production"), "{refused}");
        for screen in [
            include_str!("../../../tests/fixtures/screens/claude/approval-bash-real.txt"),
            include_str!("../../../tests/fixtures/screens/claude/plan-wide-real.txt"),
        ] {
            assert_eq!(picks(screen, "1"), Ok(None), "{screen}");
        }
        drop(host);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn an_option_is_named_by_its_number_or_its_own_words() {
        let labels = ["向下取整", "四舍五入", "Keep both"].map(String::from);
        for (said, n) in [
            ("向下取整", 1),
            (" 2 ", 2),
            ("2. 四舍五入", 2),
            ("3、keep both", 3),
            ("keep both", 3),
        ] {
            assert_eq!(named(&labels, said), Some(n), "{said}");
        }
        // Close is not it: the user agreed to one option, not to a guess.
        for said in ["", "0", "4", "2. 向下取整", "向下取整吧", "20", "都行"] {
            assert_eq!(named(&labels, said), None, "{said}");
        }
    }
}
