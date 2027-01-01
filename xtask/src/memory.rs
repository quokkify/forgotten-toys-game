//! How much memory the game has taken in a measurement of `./play bench`, from what the system has
//! told about its processes. What is not certain is not told: whoever reads the verdict could not see
//! that it is about another program.

use std::collections::BTreeSet;

use serde::Serialize;

/// The last seconds of a measurement, which are all in the fight.
const FIGHT: f64 = 50.0;

/// A process of Safari may be that of the page if it has worked at least this part of the time that
/// the page itself has counted. The page counts only its frames, so its process has worked longer
/// than that. Half leaves room for frames that had to wait for the graphics, and for the clock of
/// Safari. Another tab may work as much, and then nothing tells them apart. So there must be only one
/// such process.
const WORK_SHARE: f64 = 0.5;

/// What all programs with web pages have: a process for the page, and one that draws for all pages.
const PAGE: &str = "com.apple.WebKit.WebContent";
const DRAWING: &str = "com.apple.WebKit.GPU";
/// The names of Safari's own ones begin with it.
const SAFARI: &str = "Safari";

/// What there was to see at a moment.
pub struct Look {
    /// In seconds.
    time: f64,
    processes: Vec<Process>,
}

struct Process {
    pid: u32,
    /// The file that runs.
    program: String,
    /// What the system calls it. Empty if it does not.
    name: String,
    /// `None` if the process was gone already.
    usage: Option<Usage>,
}

#[derive(Clone, Copy)]
struct Usage {
    megabytes: f64,
    /// For how many seconds a processor has worked for it, ever since it began.
    worked: f64,
}

/// In megabytes, the most at any moment.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Memory {
    pub fight: f64,
    /// Before that, while the game loads its pictures.
    pub entrance: f64,
    /// What `fight` is made of.
    pub processes: Vec<Counted>,
    /// How often there was a look in the fight.
    pub looks: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Counted {
    pub pid: u32,
    pub name: String,
    pub megabytes: f64,
    /// What it had before the game began, which does not count.
    pub before: f64,
}

impl Process {
    fn is_of_safari(&self) -> bool {
        self.name.starts_with(SAFARI)
    }

    /// For the player.
    fn label(&self) -> &str {
        match &*self.name {
            "" => &self.program,
            name => name,
        }
    }
}

/// A process that counts.
struct Part {
    pid: u32,
    /// For the player.
    role: &'static str,
    before: f64,
}

impl Look {
    fn process(&self, pid: u32) -> Option<&Process> {
        self.processes.iter().find(|process| process.pid == pid)
    }

    fn usage(&self, pid: u32) -> Option<Usage> {
        self.process(pid)?.usage
    }

    /// Those of `parts` that were there.
    fn counted(&self, parts: &[Part]) -> Vec<Counted> {
        let counted = |part: &Part| {
            let process = self.process(part.pid)?;
            Some(Counted {
                pid: part.pid,
                name: process.label().to_owned(),
                megabytes: process.usage?.megabytes,
                before: part.before,
            })
        };
        parts.iter().filter_map(counted).collect()
    }
}

/// Reads what `play` has written down: for every look a line with the time, one for each process, and
/// what `top` has told about them.
pub fn looks(text: &str) -> Vec<Look> {
    let mut looks: Vec<Look> = Vec::new();
    for line in text.lines() {
        let Some((first, rest)) = line.split_once(' ') else {
            continue;
        };
        if first == "at" {
            looks.extend(rest.parse().ok().map(|time| Look {
                time,
                processes: Vec::new(),
            }));
            continue;
        }
        let Some(Look { processes, .. }) = looks.last_mut() else {
            continue;
        };
        if first == "process" {
            processes.extend(process(rest));
        } else if let Ok(pid) = first.parse::<u32>()
            && let Some(process) = processes.iter_mut().find(|process| process.pid == pid)
        {
            process.usage = usage(rest);
        }
    }
    looks
}

fn process(line: &str) -> Option<Process> {
    let (pid, rest) = line.split_once(' ')?;
    let (path, name) = rest.split_once(" \"LSDisplayName\"=").unwrap_or((rest, ""));
    let name = name.trim().strip_prefix('"');
    Some(Process {
        pid: pid.parse().ok()?,
        program: path.rsplit('/').next()?.to_owned(),
        name: name
            .and_then(|name| name.strip_suffix('"'))
            .unwrap_or_default()
            .to_owned(),
        usage: None,
    })
}

/// From `81M 00:06.43`.
fn usage(text: &str) -> Option<Usage> {
    let mut words = text.split_whitespace();
    // A sign tells whether it has grown.
    let size = words.next()?.trim_end_matches(['+', '-']);
    let number = size.trim_end_matches(char::is_alphabetic);
    let unit = match &size[number.len()..] {
        "B" => 1.0 / 1024.0 / 1024.0,
        "K" => 1.0 / 1024.0,
        "M" => 1.0,
        "G" => 1024.0,
        _ => return None,
    };
    let mut worked = 0.0;
    for part in words.next()?.split(':') {
        worked = worked * 60.0 + part.parse::<f64>().ok()?;
    }
    Some(Usage {
        megabytes: number.parse::<f64>().ok()? * unit,
        worked,
    })
}

/// Of the app, which is the only process in the looks.
pub fn of_app(looks: &[Look]) -> Result<Memory, String> {
    let (entrance, fight) = entrance_and_fight(looks)?;
    let app = fight[0].processes.first().ok_or("игры не видно")?;
    let part = Part {
        pid: app.pid,
        role: "процесс игры",
        before: 0.0,
    };
    memory(entrance, fight, &[part])
}

/// Of a page in Safari, which has `worked` for so many seconds in every second of the fight. The first
/// look is from before the page was opened.
///
/// It is the whole process of the page, and what the process that draws for all pages has gained.
pub fn of_safari(looks: &[Look], worked: f64) -> Result<Memory, String> {
    let (before, looks) = looks.split_first().ok_or(NO_LOOKS)?;
    let (entrance, fight) = entrance_and_fight(looks)?;
    let page = Part {
        pid: page(fight, worked)?,
        role: "процесс страницы",
        before: 0.0,
    };
    let memory = memory(entrance, fight, &[page, drawing(before, fight)?])?;
    match &memory.processes[..] {
        [_, drawing] if drawing.megabytes <= drawing.before => Err(format!(
            "процесс, который рисует страницы Safari, занял не больше, чем до игры: {:.0} МБ",
            drawing.before
        )),
        _ => Ok(memory),
    }
}

const NO_LOOKS: &str = "о процессах в бою ничего не записано";

fn entrance_and_fight(looks: &[Look]) -> Result<(&[Look], &[Look]), String> {
    let end = looks.last().ok_or(NO_LOOKS)?.time;
    let (entrance, fight) = looks.split_at(looks.partition_point(|look| look.time < end - FIGHT));
    match entrance.is_empty() || fight.len() < 2 {
        true => Err(NO_LOOKS.to_owned()),
        false => Ok((entrance, fight)),
    }
}

/// The process of the page, by how much it works.
fn page(fight: &[Look], worked: f64) -> Result<u32, String> {
    let has_worked = |pid: u32| {
        let usage = |look: &Look| Some((look.time, look.usage(pid)?.worked));
        let mut usages = fight.iter().filter_map(usage);
        let (Some((begin, before)), Some((end, after))) = (usages.next(), usages.next_back())
        else {
            return false;
        };
        after - before >= WORK_SHARE * worked * (end - begin)
    };
    let mut names = BTreeSet::new();
    let mut busy: Vec<&Process> = Vec::new();
    for process in fight.iter().flat_map(|look| &look.processes) {
        names.insert(process.label());
        if process.program.starts_with(PAGE)
            && (process.is_of_safari() || process.name.is_empty())
            && busy.iter().all(|other| other.pid != process.pid)
            && has_worked(process.pid)
        {
            busy.push(process);
        }
    }
    match &busy[..] {
        [page] if page.is_of_safari() => Ok(page.pid),
        [page] => Err(format!("неизвестно, чей процесс {}", page.pid)),
        [] if names.iter().any(|name| name.starts_with(SAFARI)) => {
            Err("ни один процесс Safari не работал столько, сколько страница".to_owned())
        }
        [] if names.is_empty() => Err("процессов Safari не видно".to_owned()),
        [] => {
            let names = Vec::from_iter(names).join(", ");
            Err(format!("процессов Safari не видно, есть только: {names}"))
        }
        many => {
            let pids = Vec::from_iter(many.iter().map(|process| process.pid.to_string()));
            let pids = pids.join(" и ");
            Err(format!("страницу не отличить, работают процессы {pids}"))
        }
    }
}

/// The process that draws for all pages of Safari. It must be the same one all the time.
fn drawing(before: &Look, fight: &[Look]) -> Result<Part, String> {
    let looks = fight.iter().chain([before]);
    let processes = looks.flat_map(|look| &look.processes);
    let drawing = processes.filter(|process| process.program == DRAWING && process.is_of_safari());
    let pids = BTreeSet::from_iter(drawing.map(|process| process.pid));
    let &[pid] = &Vec::from_iter(pids)[..] else {
        return Err("процесса, который рисует страницы Safari, не видно или он не один".to_owned());
    };
    let before = match before.process(pid) {
        Some(process) => process.usage.map(|usage| usage.megabytes),
        None => Some(0.0),
    };
    Ok(Part {
        pid,
        role: "процесс, который рисует страницы Safari,",
        before: before.ok_or("неизвестно, сколько занимал до игры процесс, который рисует")?,
    })
}

fn memory(entrance: &[Look], fight: &[Look], parts: &[Part]) -> Result<Memory, String> {
    for part in parts {
        if fight.iter().any(|look| look.usage(part.pid).is_none()) {
            return Err(format!("{} пропал во время боя ({})", part.role, part.pid));
        }
    }
    let sum = |counted: &[Counted]| -> f64 {
        let own = counted.iter().map(|part| part.megabytes - part.before);
        own.sum()
    };
    let fights = fight.iter().map(|look| look.counted(parts));
    let most = fights.max_by(|a, b| sum(a).total_cmp(&sum(b)));
    let processes = most.ok_or(NO_LOOKS)?;
    let entrances = entrance.iter().map(|look| sum(&look.counted(parts)));
    Ok(Memory {
        fight: sum(&processes),
        entrance: entrances.fold(0.0, f64::max),
        processes,
        looks: fight.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A process as `play` writes it down: its number, program, name, megabytes and seconds of work.
    type Row<'a> = (u32, &'a str, &'a str, u32, f64);

    /// As much as the page says that it has worked, in every second.
    const WORKED: f64 = 0.12;

    fn look(time: u32, rows: &[Row]) -> String {
        let mut text = format!("at {time}\n");
        for (pid, program, name, ..) in rows {
            let name = match *name {
                "" => "[ NULL ] ".to_owned(),
                name => format!("\"{name}\""),
            };
            let folder = "/System/Library/Frameworks/WebKit.framework";
            text += &format!("process {pid} {folder}/{program} \"LSDisplayName\"={name}\n");
        }
        text += "Processes: 594 total, 2 running, 592 sleeping, 3370 threads \n\
                 2027/01/01 08:41:57\n\nPID    MEM TIME    \n";
        for (pid, _, _, megabytes, worked) in rows {
            let (minutes, seconds) = (worked / 60.0, worked % 60.0);
            text += &format!("{pid}  {megabytes}M {:02}:{seconds:05.2}\n", minutes as u32);
        }
        text
    }

    /// Looks at Safari: one before the page, two while it loads, and then the fight, in which the rows
    /// are those of `fight` with what they have worked per second.
    fn safari(before: &[Row], fight: impl Fn(u32) -> Vec<Row<'static>>) -> String {
        let mut text = look(1000, before);
        for time in [1002, 1008].into_iter().chain((1020..=1070).step_by(5)) {
            let mut rows = fight(time);
            for row in &mut rows {
                row.4 *= f64::from(time - 1000);
            }
            text += &look(time, &rows);
        }
        text
    }

    const TAB: Row = (11, PAGE, "Safari Web Content", 150, 0.2);
    const PAINTER: Row = (20, DRAWING, "Safari Graphics and Media", 175, 0.1);
    const IDLE: Row = (12, PAGE, "Safari Web Content (Prewarmed)", 30, 0.001);
    const PAINTER_BEFORE: Row = (20, DRAWING, "Safari Graphics and Media", 80, 300.0);

    #[test]
    fn reads_what_the_system_tells() {
        let text = "at 1767253317\n\
            process 49616 /System/a.xpc/Contents/MacOS/com.apple.WebKit.WebContent \"LSDisplayName\"=\"Handy Web Content\"\n\
            process 7 target/release/app \"LSDisplayName\"=[ NULL ] \n\
            process 8 target/release/gone \"LSDisplayName\"=[ NULL ] \n\
            Processes: 594 total, 2 running, 592 sleeping, 3370 threads \n\
            Load Avg: 1.43, 1.33, 1.62 \n\n\
            PID    MEM TIME    \n\
            49616  81M 00:06.43\n\
            7      1597M+ 26:50:14\n\
            at 1767253318\n";
        let looks = looks(text);
        assert_eq!((looks.len(), looks[0].time), (2, 1767253317.0));
        let [web, app, gone] = &looks[0].processes[..] else {
            panic!("three processes expected");
        };
        assert_eq!(
            (web.pid, &*web.program, &*web.name),
            (49616, PAGE, "Handy Web Content")
        );
        let usage = |process: &Process| process.usage.map(|u| (u.megabytes, u.worked));
        assert_eq!(usage(web), Some((81.0, 6.43)));
        assert_eq!((&*app.program, &*app.name), ("app", ""));
        assert_eq!(usage(app), Some((1597.0, 96614.0)));
        assert_eq!(usage(gone), None);
        assert!(looks[1].processes.is_empty());
    }

    #[test]
    fn megabytes_come_in_all_sizes() {
        let text = "at 1\nprocess 1 a x\nprocess 2 a x\nprocess 3 a x\n\
                    1 512K 78:32.15\n2 2G 00:00.00\n3 1048576B 00:00.00\n";
        let looks = looks(text);
        let usages = looks[0]
            .processes
            .iter()
            .map(|process| process.usage.unwrap());
        let megabytes: Vec<f64> = usages.clone().map(|usage| usage.megabytes).collect();
        assert_eq!(megabytes, [0.5, 2048.0, 1.0]);
        assert_eq!(usages.map(|usage| usage.worked).next(), Some(4712.15));
    }

    #[test]
    fn the_app_is_counted_as_a_whole() {
        let app = |time, megabytes| look(time, &[(7, "app", "", megabytes, 1.0)]);
        let samples = [
            (1000, 80),
            (1001, 340),
            (1002, 310),
            (1025, 210),
            (1050, 230),
            (1070, 220),
        ];
        let text: String = samples
            .map(|(time, megabytes)| app(time, megabytes))
            .concat();
        let memory = of_app(&looks(&text)).unwrap();
        assert_eq!(
            (memory.fight, memory.entrance, memory.looks),
            (230.0, 340.0, 3)
        );
        let counted = Counted {
            pid: 7,
            name: "app".to_owned(),
            megabytes: 230.0,
            before: 0.0,
        };
        assert_eq!(memory.processes, [counted]);

        assert!(of_app(&looks("")).is_err());
        assert!(of_app(&looks("at 1000\nat 1060\n")).is_err());
        // It ended before the fight.
        assert!(of_app(&looks(&(app(1000, 80) + &app(1010, 90)))).is_err());
    }

    #[test]
    fn a_page_counts_with_what_it_adds_to_the_drawing_for_all_tabs() {
        let text = safari(&[IDLE, PAINTER_BEFORE], |time| {
            let page = if time == 1045 { 160 } else { 150 };
            let loading = if time < 1020 { 300 } else { page };
            vec![
                (11, PAGE, "Safari Web Content", loading, 0.2),
                IDLE,
                PAINTER,
            ]
        });
        let memory = of_safari(&looks(&text), WORKED).unwrap();
        assert_eq!(
            (memory.fight, memory.entrance, memory.looks),
            (255.0, 395.0, 11)
        );
        let [page, drawing] = &memory.processes[..] else {
            panic!("{memory:?}");
        };
        assert_eq!((page.pid, page.megabytes, page.before), (11, 160.0, 0.0));
        assert_eq!(
            (drawing.pid, drawing.megabytes, drawing.before),
            (20, 175.0, 80.0)
        );
        assert_eq!(drawing.name, "Safari Graphics and Media");
    }

    #[test]
    fn a_safari_that_was_not_there_before_counts_as_a_whole() {
        let handy = (30, DRAWING, "Handy Graphics and Media", 12, 1.0);
        // WebKit has such a program for pages too.
        const GUARDED: &str = "com.apple.WebKit.WebContent.EnhancedSecurity";
        let page = (11, GUARDED, "Safari Web Content", 150, 0.2);
        let text = safari(&[handy], |_| vec![page, IDLE, PAINTER, handy]);
        let memory = of_safari(&looks(&text), WORKED).unwrap();
        assert_eq!(memory.fight, 325.0);
        assert_eq!(memory.processes[1].before, 0.0);
    }

    #[test]
    fn a_tab_that_does_a_little_is_not_taken_for_the_page() {
        let other = (13, PAGE, "Safari Web Content", 900, 0.4 * WORKED);
        let text = safari(&[other, PAINTER_BEFORE], |_| vec![other, TAB, PAINTER]);
        let memory = of_safari(&looks(&text), WORKED).unwrap();
        assert_eq!(memory.processes[0].pid, 11);
    }

    #[test]
    fn what_is_not_certain_is_not_measured() {
        let before = [IDLE, PAINTER_BEFORE];
        let busy = (13, PAGE, "Safari Web Content", 400, 0.6 * WORKED);
        let very_busy = (13, PAGE, "Safari Web Content", 400, 0.9);
        let nameless = (14, PAGE, "", 400, 0.9);
        let other_painter = (21, DRAWING, "Safari Graphics and Media", 90, 0.1);
        let small_painter = (20, DRAWING, "Safari Graphics and Media", 80, 0.1);
        let handy = [
            (30, DRAWING, "Handy Graphics and Media", 12, 1.0),
            (31, PAGE, "Handy Web Content", 24, 0.9),
            (32, PAGE, "Handy Web Content", 24, 0.0),
        ];
        let until = |last: u32, row: Row<'static>, next: Option<Row<'static>>| {
            move |time| match time > last {
                true => [Some(PAINTER), next].into_iter().flatten().collect(),
                false => vec![PAINTER, row],
            }
        };
        for (text, reason) in [
            // The program of another owner, although it is the busiest of all.
            (
                safari(&handy, |_| handy.to_vec()),
                "есть только: Handy Graphics and Media, Handy Web Content",
            ),
            (safari(&[], |_| vec![]), "не видно"),
            // The system does not name it, and it does nothing.
            (
                safari(&[], |_| vec![(14, PAGE, "", 400, 0.0)]),
                "есть только: com.apple.WebKit.WebContent",
            ),
            // Another tab that does as much, or much more.
            (safari(&before, |_| vec![TAB, busy, PAINTER]), "11 и 13"),
            (
                safari(&before, |_| vec![very_busy, TAB, PAINTER]),
                "13 и 11",
            ),
            // Nobody works as much as the game.
            (safari(&before, |_| vec![IDLE, PAINTER]), "столько"),
            // Whose is it?
            (safari(&before, |_| vec![nameless, IDLE, PAINTER]), "14"),
            // The page is gone, or goes on in another process.
            (safari(&before, until(1050, TAB, None)), "пропал"),
            (
                safari(&before, until(1040, TAB, Some(very_busy))),
                "11 и 13",
            ),
            // The process that draws.
            (safari(&before, |_| vec![TAB, IDLE]), "рисует"),
            (
                safari(&before, |_| vec![TAB, PAINTER, other_painter]),
                "рисует",
            ),
            (safari(&[other_painter], |_| vec![TAB, PAINTER]), "рисует"),
            (safari(&before, |_| vec![TAB, small_painter]), "не больше"),
            // No looks, or too few.
            (String::new(), "ничего"),
            (look(1000, &before), "ничего"),
        ] {
            let told = of_safari(&looks(&text), WORKED).expect_err(reason);
            assert!(told.contains(reason), "{told} instead of {reason}");
        }
    }

    #[test]
    fn a_process_that_was_gone_for_a_look_is_not_measured() {
        let text = safari(&[PAINTER_BEFORE], |_| vec![TAB, PAINTER]);
        // `top` was too late for the page once, and for the drawing before the game.
        let without = |line: &str| {
            let (head, tail) = text.split_once(line).expect(line);
            of_safari(&looks(&format!("{head}{tail}")), WORKED)
        };
        assert!(
            without("11  150M 00:10.00\n")
                .unwrap_err()
                .contains("пропал")
        );
        assert!(
            without("20  80M 05:00.00\n")
                .unwrap_err()
                .contains("рисует")
        );
    }
}
