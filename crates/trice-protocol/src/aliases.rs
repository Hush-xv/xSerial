//! Name matching data from rokath/trice v2.0.0 internal/id/aliasTags.go.
//! MIT, see ../TRICE-LICENSE.md. Evaluated only during dictionary compilation.
const RULES: &[(&str, &str, &str)] = &[
    ("FATAL", "fatal", "nonfatal non_fatal"),
    (
        "CRITICAL",
        "critical crit",
        "criterion criteria critic critique noncritical non_critical criticalsection critical_section criticalregion critical_region criticalpath critical_path",
    ),
    (
        "ERROR",
        "error err",
        "interrupt override overridden overriding ferrite ferromagnet ferric ferrous ferrule terrain territory terrestrial berry cherry",
    ),
    (
        "WARNING",
        "warning warn wrn",
        "nowarn no_warn nowarning no_warning",
    ),
    (
        "INFO",
        "informal info inf",
        "infrared infrastructure infer inflect infix infimum infinite infinity inflate inflation inflating inflow influx influence infill infect",
    ),
    (
        "DEBUG",
        "debug dbg deb db",
        "readback readbinary readbit readbyte readblock readbuffer feedback seedbed broadband deadband fieldbus fieldbuffer modbus redblack codebase codeblock codebook modebit debit debt debounce deblock debian loadbalance loadbalancing",
    ),
    (
        "TRACE",
        "trace tr",
        "abstract attribute constrain contract contrast control electric electrode electron entries entry entropy extract instrument intrinsic matrix matrices metric retrieve retrieval stream strength stress stride string strip strobe strong struct track trap tray treat tree trend tremor transact transceiver transfer transform transient transistor transit translate translation translator transmission transmit transparent transparency transpose transposition transport transducer trial triangle triangular trigger trim trip tristate tri_state true truncate truncation try ultrasonic ultrasound ultraviolet",
    ),
    ("VERBOSE", "verbose", "nonverbose non_verbose"),
];
pub(super) fn level(lower: &str) -> Option<&'static str> {
    let excluded = RULES
        .iter()
        .flat_map(|r| r.2.split_ascii_whitespace())
        .flat_map(|word| lower.match_indices(word).map(|(i, w)| i..i + w.len()))
        .collect::<Vec<_>>();
    let mut best = 0;
    let mut found = None;
    for &(tag, words, _) in RULES {
        for word in words.split_ascii_whitespace() {
            if word.len() > best
                && lower.match_indices(word).any(|(i, _)| {
                    !excluded
                        .iter()
                        .any(|r| r.start <= i && i + word.len() <= r.end)
                })
            {
                best = word.len();
                found = Some(tag);
            }
        }
    }
    found
}
