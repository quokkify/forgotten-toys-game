//! What the address of the page asks for, for example `?backend=webgl2&bench=60`.

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Flags {
    /// Not WebGPU, even if the browser has it.
    pub webgl2: bool,
    /// For how many seconds in the world to measure the frames.
    pub bench: Option<u32>,
    /// To compare the rules of the game with those of the server instead of playing.
    pub selftest: bool,
}

impl Flags {
    /// `query` is what follows the `?`, with or without it. What makes no sense is left out.
    pub fn parse(query: &str) -> Self {
        let mut flags = Self::default();
        for part in query.trim_start_matches('?').split('&') {
            match part.split_once('=').unwrap_or((part, "")) {
                ("backend", "webgl2") => flags.webgl2 = true,
                ("bench", secs) => flags.bench = secs.parse().ok().filter(|secs| *secs > 0),
                ("selftest", _) => flags.selftest = true,
                _ => {}
            }
        }
        flags
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_url_flags() {
        let flags = |webgl2, bench, selftest| Flags {
            webgl2,
            bench,
            selftest,
        };
        for (query, expected) in [
            ("", flags(false, None, false)),
            ("?", flags(false, None, false)),
            ("?backend=webgl2&bench=60", flags(true, Some(60), false)),
            ("bench=60&backend=webgl2", flags(true, Some(60), false)),
            ("?selftest", flags(false, None, true)),
            ("?selftest=&bench=5", flags(false, Some(5), true)),
            // Rubbish says nothing, and what is around it still counts.
            ("?backend=vulkan&bench=5", flags(false, Some(5), false)),
            ("?backend=webgpu", flags(false, None, false)),
            ("?bench=&backend=webgl2", flags(true, None, false)),
            ("?bench=fast&&=&==&x=1&%&selftest", flags(false, None, true)),
            ("?bench=-1", flags(false, None, false)),
            ("?bench=0", flags(false, None, false)),
            ("?bench=1e9", flags(false, None, false)),
            ("?bench=99999999999", flags(false, None, false)),
            ("?Backend=webgl2&backend=WebGL2", flags(false, None, false)),
            ("?backendwebgl2&bench", flags(false, None, false)),
        ] {
            assert_eq!(Flags::parse(query), expected, "{query}");
        }
    }
}
