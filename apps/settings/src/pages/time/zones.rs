pub use doma_toolkit::zones::*;
#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use jiff::Timestamp;

    /// A few lines of the real tables.
    pub fn tables() -> Tables {
        Tables {
            places: "# comment\n\
                AR\t-3436-05827\tAmerica/Argentina/Buenos_Aires\tBuenos Aires (BA, CF)\n\
                DE\t+5230+01322\tEurope/Berlin\tmost of Germany\n\
                GB\t+513030-0000731\tEurope/London\n\
                IN\t+2232+08822\tAsia/Kolkata\n\
                JP\t+353916+1394441\tAsia/Tokyo\n\
                US\t+404251-0740023\tAmerica/New_York\tEastern (most areas)\n\
                US\t+421953-0830245\tAmerica/Detroit\tEastern - MI (most areas)\n\
                US\t+411745-0863730\tAmerica/Indiana/Knox\tCentral - IN (Starke)\n\
                US\t+340308-1181434\tAmerica/Los_Angeles\tPacific\n"
                .into(),
            countries: "# comment\nAR\tArgentina\nDE\tGermany\nGB\tBritain (UK)\nIN\tIndia\nJP\tJapan\nUS\tUnited States\n"
                .into(),
            links: "# version 2026c\nR A 1916 o - Jun 14 23s 1 S\nL Etc/GMT GMT\nL America/Los_Angeles US/Pacific\nL America/Los_Angeles PST8PDT\n\
                L Europe/London GB\nL Asia/Kolkata Asia/Calcutta\nL Etc/UTC Etc/Zulu\nL Etc/Zulu Zulu\n"
                .into(),
        }
    }

    pub fn names() -> Vec<String> {
        [
            "America/Argentina/Buenos_Aires",
            "America/Detroit",
            "America/Indiana/Knox",
            "America/Los_Angeles",
            "America/New_York",
            "Asia/Calcutta",
            "Asia/Kolkata",
            "Asia/Tokyo",
            "Etc/GMT",
            "Etc/GMT+5",
            "Etc/UTC",
            "Europe/Berlin",
            "Europe/London",
            "GB",
            "GMT",
            "PST8PDT",
            "US/Pacific",
            "UTC",
            "Zulu",
        ]
        .map(str::to_owned)
        .to_vec()
    }

    fn zones() -> Zones {
        Zones::new(&names(), &tables(), winter())
    }

    fn winter() -> Timestamp {
        "2026-12-24T13:05:00Z".parse().unwrap()
    }

    fn found(typed: &str) -> Vec<String> {
        let zones = zones();
        let found = zones.find(typed);
        let line = |at: usize| {
            let zone = zones.at(at).unwrap();
            format!("{} {}", zone.place(), difference(zone.offset))
        };
        found.into_iter().map(line).collect()
    }

    #[test]
    fn the_list_has_cities_and_no_older_names() {
        assert_eq!(
            found(" "),
            [
                "Berlin, Germany UTC+1",
                "Buenos Aires, Argentina UTC\u{2212}3",
                "Detroit, United States UTC\u{2212}5",
                "Knox, Indiana, United States UTC\u{2212}6",
                "Kolkata, India UTC+5:30",
                "London, Britain (UK) UTC",
                "Los Angeles, United States UTC\u{2212}8",
                "New York, United States UTC\u{2212}5",
                "Tokyo, Japan UTC+9",
                "UTC UTC",
            ]
        );
    }

    #[test]
    fn whatever_people_type_leads_there() {
        let first = |typed: &str| found(typed).first().cloned().unwrap_or_default();
        for (typed, city) in [
            ("los", "Los Angeles"),
            ("LOS ANG", "Los Angeles"),
            ("angeles", "Los Angeles"),
            ("pst", "Los Angeles"),
            ("PDT", "Los Angeles"),
            ("US/Pacific", "Los Angeles"),
            ("PST8PDT", "Los Angeles"),
            ("America/Los_Angeles", "Los Angeles"),
            ("san francisco", "Los Angeles"),
            ("utc-8", "Los Angeles"),
            ("\u{2212}8", "Los Angeles"),
            ("germany", "Berlin"),
            ("berlin, germany", "Berlin"),
            ("cest", "Berlin"),
            ("münchen", "Berlin"),
            ("gb", "London"),
            ("uk", "London"),
            ("bst", "London"),
            ("calcutta", "Kolkata"),
            ("+5:30", "Kolkata"),
            ("eastern", "New York"),
            ("usa", "Los Angeles"),
            ("zulu", "UTC"),
            ("Etc/UTC", "UTC"),
        ] {
            let first = first(typed);
            assert!(first.starts_with(city), "{typed}: {first}");
        }
        assert_eq!(found("los").len(), 1);
        for nothing in ["atlantis", "?", "gmt+5 oclock", "+99", "etc gmt 5"] {
            assert!(found(nothing).is_empty(), "{nothing}: {:?}", found(nothing));
        }
    }

    #[test]
    fn an_older_name_in_the_profile_is_still_known() {
        let zones = zones();
        let place = |key: &str| zones.get(key).map(Zone::place);
        assert_eq!(
            place("US/Pacific").as_deref(),
            Some("Los Angeles, United States")
        );
        assert_eq!(place("Etc/GMT+5").as_deref(), Some("GMT+5"));
        assert_eq!(place("Mars/Base"), None);
    }

    #[test]
    fn it_works_without_the_tables() {
        let zones = Zones::new(&names(), &Tables::default(), winter());
        let first = |typed: &str| {
            let at = zones.find(typed).first().copied()?;
            zones.at(at).map(Zone::place)
        };
        assert_eq!(first("los").as_deref(), Some("Los Angeles, America"));
        assert_eq!(first("pst").as_deref(), Some("Los Angeles, America"));
        assert_eq!(first("us/pacific").as_deref(), Some("Pacific"));
        let all = zones.find("");
        let shown = |key: &str| all.iter().any(|at| zones.at(*at).unwrap().key == key);
        assert!(shown("Europe/Berlin") && shown("UTC"));
        assert!(!shown("US/Pacific") && !shown("PST8PDT"));
    }

    /// Whatever the database of this computer has, it can be read.
    #[test]
    fn reads_the_tables_of_this_computer() {
        let zones = Zones::load(Vec::new(), winter());
        for (typed, key) in [("los", "America/Los_Angeles"), ("berlin", "Europe/Berlin")] {
            let at = zones.find(typed)[0];
            assert_eq!(zones.at(at).unwrap().key, key);
        }
    }
}
