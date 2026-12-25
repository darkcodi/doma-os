use super::*;

fn say(typed: &str) -> Option<String> {
    answer(typed, Notation::Point).map(|a| format!("{} {}", a.asked, a.text))
}

fn is(typed: &str) -> String {
    match answer(typed, Notation::Point) {
        Some(answer) => answer.text,
        None => format!("no answer to {typed}"),
    }
}

#[test]
fn the_sum_of_the_mock() {
    assert_eq!(say("12*7").as_deref(), Some("12*7 = 84"));
}

#[test]
fn nothing_is_rounded_on_the_way() {
    assert_eq!(is("0.1+0.2"), "0.3");
    assert_eq!(is("1/3*3"), "1");
    assert_eq!(is("(1/3+1/7)*21"), "10");
    assert_eq!(is("9007199254740993+0"), "9007199254740993");
    assert_eq!(is("2^100"), "1267650600228229401496703205376");
    assert_eq!(is("1/2^10"), "0.0009765625");
}

#[test]
fn an_answer_that_had_to_be_rounded_says_so() {
    assert_eq!(say("1/3").as_deref(), Some("1/3 ≈ 0.33333333"));
    assert_eq!(say("2/3").as_deref(), Some("2/3 ≈ 0.66666667"));
    assert_eq!(is("1/300"), "0.0033333333");
    assert_eq!(say("100/7").as_deref(), Some("100/7 ≈ 14.28571429"));
    assert!(answer("1/8", Notation::Point).unwrap().exact);
}

#[test]
fn signs_and_brackets_follow_the_rules_of_school() {
    assert_eq!(is("2+3*4"), "14");
    assert_eq!(is("(2+3)*4"), "20");
    assert_eq!(is("2(3+4)"), "14");
    assert_eq!(is("(1+2)(3+4)"), "21");
    assert_eq!(is("10-4-3"), "3");
    assert_eq!(is("-2^2"), "-4");
    assert_eq!(is("2^3^2"), "512");
    assert_eq!(is("2^-1"), "0.5");
    assert_eq!(is("5 - -3"), "8");
    assert_eq!(is("12x7"), "84");
    assert_eq!(is("12 × 7 ÷ 2"), "42");
    assert_eq!(is("0^0+(-1)^99999"), "0");
}

#[test]
fn half_a_sum_answers_what_stands_there() {
    assert_eq!(say("12*7+").as_deref(), Some("12*7 = 84"));
    assert_eq!(say("12*7+(").as_deref(), Some("12*7 = 84"));
    assert_eq!(say("2*(3+4").as_deref(), Some("2*(3+4) = 14"));
    assert_eq!(say(" 12*7 = ").as_deref(), Some("12*7 = 84"));
    assert_eq!(say("12*"), None);
}

#[test]
fn percent_works_as_on_a_pocket_calculator() {
    assert_eq!(is("200+10%"), "220");
    assert_eq!(is("200-10%"), "180");
    assert_eq!(is("100+10%+10%"), "121");
    assert_eq!(is("10% of 250"), "25");
    assert_eq!(is("250*10%"), "25");
    assert_eq!(is("5%+2.5%"), "7.5%");
    assert_eq!(is("80 kg - 5%"), "76 kg");
    assert_eq!(is("50/20%"), "250");
}

#[test]
fn units_are_put_together_and_converted() {
    assert_eq!(is("3 kg + 200 g"), "3.2 kg");
    assert_eq!(is("5 km in miles").split(' ').nth(1), Some("mi"));
    assert_eq!(is("1 mi to km"), "1.609344 km");
    assert_eq!(is("5 ft 3 in in cm"), "160.02 cm");
    assert_eq!(is("5 in cm"), "12.7 cm");
    assert_eq!(is("10 cm in in"), "3.93700787 in");
    assert_eq!(is("90 min in h"), "1.5 h");
    assert_eq!(is("24 h in days"), "1 day");
    assert_eq!(is("1.4 GB / 700 MB"), "2");
    assert_eq!(is("1 GiB in MB"), "1073.741824 MB");
    assert_eq!(is("100 km/h in m/s"), "27.77777778 m/s");
    assert_eq!(is("3 m * 4 m"), "12 m²");
    assert_eq!(is("1 gal in l"), "3.785411784 l");
    assert_eq!(is("(2 h + 30 min) * 3"), "7.5 h");
    assert_eq!(is("10 cm + 5 cm in"), "15 cm");
}

#[test]
fn temperatures_have_a_scale_that_starts_elsewhere() {
    assert_eq!(is("20 °C in °F"), "68 °F");
    assert_eq!(is("212 f to c"), "100 °C");
    assert_eq!(is("-40 c in f"), "-40 °F");
    assert_eq!(is("0 c in k"), "273.15 K");
    assert_eq!(say("20 c + 5 c"), None);
}

#[test]
fn numbers_can_be_written_the_local_way() {
    let is = |typed, notation| answer(typed, notation).unwrap().text;
    assert_eq!(is("1,500*2", Notation::Point), "3000");
    assert_eq!(is("1,500*2", Notation::Comma), "3");
    assert_eq!(is("1.500*2", Notation::Comma), "3000");
    assert_eq!(is("1,5*3", Notation::Point), "4,5");
    assert_eq!(is("1.5*3", Notation::Comma), "4.5");
    assert_eq!(is("1/4", Notation::Comma), "0,25");
    assert_eq!(is("1,234,567.5+0", Notation::Point), "1234567.5");
    assert_eq!(is("1.234.567,5+0", Notation::Point), "1234567,5");
    assert_eq!(is("10 000*3", Notation::Point), "30000");
    assert_eq!(is("10 000.5*2", Notation::Point), "20001");
    assert_eq!(answer("1,23,4+1", Notation::Point), None);
    assert_eq!(answer("1.2.3+1", Notation::Point), None);

    assert_eq!(Notation::for_language("en_US.UTF-8"), Notation::Point);
    assert_eq!(Notation::for_language("C"), Notation::Point);
    assert_eq!(Notation::for_language(""), Notation::Point);
    assert_eq!(Notation::for_language("de_DE.UTF-8"), Notation::Comma);
    assert_eq!(Notation::for_language("de_CH"), Notation::Point);
    assert_eq!(Notation::for_language("pt-BR"), Notation::Comma);
}

#[test]
fn the_number_alone_goes_to_the_clipboard() {
    let copy = |typed| answer(typed, Notation::Point).unwrap().copy;
    assert_eq!(copy("3 kg + 200 g"), "3.2");
    assert_eq!(copy("5%+5%"), "10");
    assert_eq!(copy("2^200"), "1.60693804e60");
    assert_eq!(is("2^200"), "1.60693804 × 10^60");
    assert_eq!(is("10^40"), "1 × 10^40");
    assert_eq!(is("1/10^20"), "1 × 10^-20");
}

#[test]
fn what_is_no_sum_has_no_answer() {
    for typed in [
        "",
        "=",
        "12",
        "5 km",
        "50%",
        "blender",
        "bl",
        "c++",
        "2026-12-24",
        "192.168.1.1",
        "7 % 3",
        "2 in 1",
        "5 km + 3",
        "5 km + 3 kg",
        "5 km in kg",
        "1/0",
        "1/(2-2)",
        "0^-1",
        "2^0.5",
        "9^9^9^9",
        "((((",
        ")",
        "()",
        "1 2+3",
        "4*5)",
        "12..5+1",
        "studio-notes.txt",
        "a+b",
        "3 of 4",
        "+",
        "5 xyz + 1",
    ] {
        assert_eq!(answer(typed, Notation::Point), None, "{typed}");
    }
}

#[test]
fn hostile_sums_end_at_once() {
    let started = std::time::Instant::now();
    for typed in [
        "(".repeat(199),
        "-".repeat(199) + "1",
        "9^9999^9999".into(),
        "999999999^5000*999999999^5000*999999999^5000/7^9999".into(),
        "1*".repeat(99) + "1",
        "9".repeat(150) + "^300",
        "1".repeat(5000) + "+1",
    ] {
        answer(&typed, Notation::Point);
    }
    assert!(started.elapsed().as_secs() < 5);
}
