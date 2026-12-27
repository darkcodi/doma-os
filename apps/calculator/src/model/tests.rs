//! What the calculator of Windows 2000 shows, case by case.
//!
//! The rules were read in the engine that Microsoft has published since (microsoft/calculator, `scicomm.cpp` and `conv.cpp`,
//! without its precedence). Only `%` is older: today × and ÷ take it as a hundredth, and back then it was always a part of
//! the first number.

use super::*;
use crate::model::Operation::*;

/// Presses buttons, written with blanks between them: `2 + 3 =`. Digits may stand together, and `12.5` is typed.
fn press(calculator: &mut Calculator, buttons: &str) {
    for word in buttons.split_whitespace() {
        let button = match word {
            "+" => Button::Do(Add),
            "-" => Button::Do(Subtract),
            "*" => Button::Do(Multiply),
            "/" => Button::Do(Divide),
            "=" => Button::Equals,
            "%" => Button::Percent,
            "sqrt" => Button::Root,
            "1/x" => Button::Reciprocal,
            "+/-" => Button::Sign,
            "<-" => Button::Backspace,
            "CE" => Button::ClearEntry,
            "C" => Button::Clear,
            "MC" => Button::MemoryClear,
            "MR" => Button::MemoryRecall,
            "MS" => Button::MemoryStore,
            "M+" => Button::MemoryAdd,
            typed => {
                for letter in typed.chars() {
                    calculator.press(match letter {
                        '.' => Button::Point,
                        digit => Button::Digit(digit.to_digit(10).expect("a digit") as u8),
                    });
                }
                continue;
            }
        };
        calculator.press(button);
    }
}

fn after(buttons: &str) -> String {
    let mut calculator = Calculator::new(Notation::Point);
    press(&mut calculator, buttons);
    calculator.display(false)
}

#[track_caller]
fn all(cases: &[(&str, &str)]) {
    for (buttons, shown) in cases {
        assert_eq!(after(buttons), *shown, "after {buttons}");
    }
}

#[test]
fn digits_are_typed_one_after_the_other() {
    all(&[
        ("", "0"),
        ("0 0 7", "7"),
        ("12.50", "12.50"),
        ("1.2.3", "1.23"),
        (".5", "0.5"),
        ("0.0", "0.0"),
        ("5 +/-", "-5"),
        ("5 +/- 3", "-53"),
        ("5 +/- +/-", "5"),
        ("0 +/-", "0"),
        ("0 +/- 5", "5"),
        // An answer has no zeros at its end.
        ("12.50 =", "12.5"),
        ("12.50 +", "12.5"),
        ("12. +", "12"),
    ]);
    let long = "1".repeat(40);
    assert_eq!(after(&long), "1".repeat(32), "there is no more room");
}

#[test]
fn backspace_takes_back_what_was_typed_and_nothing_else() {
    all(&[
        ("123 <-", "12"),
        ("1.5 <-", "1."),
        ("1.5 <- <-", "1"),
        ("7 <-", "0"),
        ("7 <- <-", "0"),
        ("7 +/- <-", "0"),
        ("0.5 +/- <- <-", "0"),
        ("5 + 17 =  <-", "22"),
        ("12 + <-", "12"),
        ("12 + <- 3 =", "15"),
    ]);
}

#[test]
fn it_calculates_from_left_to_right() {
    all(&[
        ("2 + 3 =", "5"),
        ("2 + 3 * 4 =", "20"),
        ("2 + 3 *", "5"),
        ("10 - 4 / 3 =", "2"),
        ("7 - 10 =", "-3"),
        ("8 / 2 / 2 =", "2"),
        ("5 =", "5"),
        ("5 = 3", "3"),
        ("5 = 3 + 1 =", "4"),
    ]);
}

#[test]
fn numbers_stay_exact() {
    all(&[
        ("0.1 + 0.2 =", "0.3"),
        ("1 / 3 * 3 =", "1"),
        ("1 / 3 = * 3 =", "1"),
        ("1 / 7 + 1 / 7 * 49 =", "8"),
        ("3 1/x 1/x", "3"),
        ("0.3 - 0.1 - 0.2 =", "0"),
        ("99999999999999999999 + 1 =", "100000000000000000000"),
        ("2 sqrt * 2 sqrt =", "2"),
        ("2 sqrt * 2 sqrt - 2 =", "0"),
    ]);
}

#[test]
fn another_operation_takes_the_place_of_the_last() {
    all(&[
        ("5 + - 3 =", "2"),
        ("5 + * / 2 =", "2.5"),
        ("2 + 3 + * 4 =", "20"),
        ("5 + <- - 3 =", "2"),
    ]);
}

#[test]
fn equals_again_repeats_the_last_operation() {
    all(&[
        ("2 + 3 = =", "8"),
        ("2 + 3 = = =", "11"),
        ("2 * 3 = = =", "54"),
        ("100 - 1 = =", "98"),
        // With what is typed in between.
        ("2 + 3 = 10 =", "13"),
        ("2 + 3 = 10 = =", "16"),
        ("2 + 7 = sqrt =", "10"),
        // Without a second number, it is the first one.
        ("5 + =", "10"),
        ("5 + = =", "15"),
        ("3 * =", "9"),
        ("3 * = =", "27"),
        ("5 + 3 + =", "16"),
        // An operation goes on with the answer.
        ("2 + 3 = + 4 =", "9"),
        ("2 + 3 = + =", "10"),
    ]);
}

#[test]
fn percent_is_a_part_of_the_first_number() {
    all(&[
        ("200 + 10 %", "20"),
        ("200 + 10 % =", "220"),
        ("200 - 10 % =", "180"),
        ("50 * 25 %", "12.5"),
        ("50 + 25 % =", "62.5"),
        ("80 + % =", "144"),
        // Of nothing.
        ("50 %", "0"),
        ("200 = 5 %", "10"),
    ]);
}

#[test]
fn functions_change_the_number_that_shows() {
    all(&[
        ("9 sqrt", "3"),
        ("16 sqrt sqrt", "2"),
        ("0.25 sqrt", "0.5"),
        ("2 sqrt", "1.4142135623730950488016887242097"),
        ("4 1/x", "0.25"),
        ("3 1/x", "0.33333333333333333333333333333333"),
        ("9 + sqrt", "3"),
        ("9 + sqrt =", "12"),
        ("9 + +/- =", "0"),
        ("1 + 9 sqrt =", "4"),
        ("1 + 9 sqrt 5 =", "6"),
        ("2 + 3 = +/-", "-5"),
        ("9 sqrt 5", "5"),
    ]);
}

#[test]
fn clearing() {
    all(&[
        ("5 + 3 CE", "0"),
        ("5 + 3 CE 4 =", "9"),
        ("5 + CE =", "5"),
        ("5 + 3 C", "0"),
        ("5 + 3 C 4 =", "4"),
        ("5 + 3 = C =", "0"),
        ("5 + 3 = CE =", "3"),
    ]);
}

#[test]
fn the_memory() {
    all(&[
        ("5 MS C MR", "5"),
        ("5 MS 3 M+ C MR", "8"),
        ("5 MS MC MR", "0"),
        ("5 MS 7", "7"),
        ("5 MS 2 * MR =", "10"),
        ("5 MS C 2 + MR =", "7"),
        ("5 + 3 MS =", "8"),
        ("5 + MS - 1 =", "4"),
    ]);
    let mut calculator = Calculator::new(Notation::Point);
    assert_eq!(calculator.memory(), None);
    press(&mut calculator, "2.50 M+ 0");
    assert_eq!(calculator.memory().as_deref(), Some("2.5"));
    press(&mut calculator, "1 / 0 = C");
    assert_eq!(
        calculator.memory().as_deref(),
        Some("2.5"),
        "after a mistake"
    );
    // Nothing is as good as empty.
    press(&mut calculator, "0 MS");
    assert_eq!(calculator.memory(), None);
}

#[test]
fn what_cant_be_done_is_said_and_c_goes_on() {
    all(&[
        ("5 / 0 =", "Cannot divide by zero"),
        ("5 / 0 +", "Cannot divide by zero"),
        ("0 / 0 =", "Cannot divide by zero"),
        ("0 1/x", "Cannot divide by zero"),
        ("5 +/- sqrt", "Cannot take the root of a negative number"),
        ("5 / 0 = 7", "Cannot divide by zero"),
        ("5 / 0 = MR", "Cannot divide by zero"),
        ("5 / 0 = C", "0"),
        ("5 / 0 = CE", "0"),
        ("5 / 0 = C 7 + 1 =", "8"),
        ("8 + 5 / 0 = C =", "0"),
    ]);
}

#[test]
fn very_large_and_very_small_numbers() {
    let nines = "9".repeat(32);
    all(&[
        ("2 * = = = = = = = = = =", "2048"),
        (
            &format!("{nines} * 10 ="),
            "9.9999999999999999999999999999999e+32",
        ),
        (&format!("{nines} + 1 ="), "1e+32"),
        ("0.0000000001 * =", "0.00000000000000000001"),
        ("0.0000000001 * = * = =", "1e-60"),
        ("1 / 30 =", "0.03333333333333333333333333333333"),
        ("1 / 3000 =", "3.3333333333333333333333333333333e-4"),
        ("1 / 3000 = +/-", "-3.3333333333333333333333333333333e-4"),
        ("1 / 1024 =", "0.0009765625"),
        ("2 / 3 =", "0.66666666666666666666666666666667"),
    ]);
    let squares = |start: &str, words: &str| {
        let mut calculator = Calculator::new(Notation::Point);
        press(&mut calculator, start);
        let steps = (0..100).find(|_| {
            press(&mut calculator, "* =");
            calculator.trouble().is_some()
        });
        assert!(steps.is_some(), "there is an end");
        assert_eq!(calculator.display(true), words);
        assert_eq!(calculator.copy(), None);
        press(&mut calculator, "C 1");
        assert_eq!(calculator.display(true), "1");
    };
    squares("7", "The number is too large");
    squares("0.7", "The number is too small");
}

#[test]
fn many_steps_stay_quick() {
    let mut calculator = Calculator::new(Notation::Point);
    press(&mut calculator, "1.2345678901234567890123456789 / 1.7 =");
    let start = std::time::Instant::now();
    for _ in 0..2000 {
        calculator.press(Button::Equals);
        calculator.display(true);
    }
    // A key that is held repeats 30 times a second. This is a development build, and the computer may be busy.
    assert!(start.elapsed().as_secs() < 30, "{:?}", start.elapsed());
}

#[test]
fn digits_can_stand_in_groups() {
    for (buttons, grouped, comma) in [
        ("1234567.12345", "1,234,567.12345", "1.234.567,12345"),
        ("123", "123", "123"),
        ("1234 +/-", "-1,234", "-1.234"),
        ("123456 +/-", "-123,456", "-123.456"),
        ("1000 * 1000 =", "1,000,000", "1.000.000"),
        (
            "1 / 3000 =",
            "3.3333333333333333333333333333333e-4",
            "3,3333333333333333333333333333333e-4",
        ),
        ("0 1/x", "Cannot divide by zero", "Cannot divide by zero"),
    ] {
        for (notation, shown) in [(Notation::Point, grouped), (Notation::Comma, comma)] {
            let mut calculator = Calculator::new(notation);
            press(&mut calculator, buttons);
            assert_eq!(calculator.display(true), shown);
        }
    }
}

#[test]
fn copying_and_pasting() {
    let mut calculator = Calculator::new(Notation::Point);
    let mut paste = |before: &str, text: &str, after: &str| {
        press(&mut calculator, "C");
        press(&mut calculator, before);
        calculator.paste(text);
        press(&mut calculator, after);
        calculator.copy().unwrap_or_default()
    };
    assert_eq!(paste("", "1,234.50", ""), "1234.5");
    assert_eq!(paste("", " 12 ", "+ 1 ="), "13");
    assert_eq!(paste("2 *", "-3.5e4", "="), "-70000");
    assert_eq!(paste("2 + 3 = ", "10", "="), "13");
    // It is a number like an answer: the next digit begins a new one.
    assert_eq!(paste("", "12", "3"), "3");
    for other in ["apples", "", "1+1", "1e999999", "12 34"] {
        assert_eq!(paste("7", other, "5"), "75", "{other}");
    }
    assert_eq!(paste("5 / 0 =", "3", ""), "", "only C goes on");

    let mut german = Calculator::new(Notation::Comma);
    german.paste("1.234,5");
    assert_eq!(german.copy().as_deref(), Some("1234,5"));
    german.paste(&german.copy().expect("a number"));
    assert_eq!(
        german.display(true),
        "1.234,5",
        "what is copied can be pasted"
    );
}
