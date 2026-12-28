//! Languages and countries, and how numbers, times and dates look there. The samples are what glibc's locales make of the same
//! moment and number, so they are what most apps show.

/// A locale to choose.
#[derive(Debug, PartialEq, Eq)]
pub struct Locale {
    /// Without the encoding: `de_AT`.
    pub id: &'static str,
    /// Such as `German (Austria)`.
    pub name: &'static str,
    pub number: &'static str,
    pub time: &'static str,
    pub date: &'static str,
    pub week_from: &'static str,
    pub paper: &'static str,
}

const fn of(
    id: &'static str,
    name: &'static str,
    number: &'static str,
    time: &'static str,
    date: &'static str,
    week_from: &'static str,
    paper: &'static str,
) -> Locale {
    Locale {
        id,
        name,
        number,
        time,
        date,
        week_from,
        paper,
    }
}

impl Locale {
    /// As a profile writes it. Everything is in UTF-8.
    pub fn code(&self) -> String {
        format!("{}.UTF-8", self.id)
    }
}

/// The place of the one that a profile names. Its encoding doesn't matter.
pub fn position(code: &str) -> Option<usize> {
    let id = code.split('.').next().unwrap_or_default();
    LOCALES.iter().position(|locale| locale.id == id)
}

/// What to call it. One that isn't in the list keeps its code.
pub fn name(code: &str) -> String {
    let known = position(code).map(|at| LOCALES[at].name.to_owned());
    known.unwrap_or_else(|| code.to_owned())
}

/// By name.
#[rustfmt::skip]
pub const LOCALES: &[Locale] = &[
    of("sq_AL", "Albanian (Albania)", "123.456.789,00", "02:26 MD", "27.12.26", "Monday", "A4"),
    of("ar_EG", "Arabic (Egypt)", "123,456,789.00", "02:26 م", "27 ديس, 2026", "Saturday", "A4"),
    of("ar_SA", "Arabic (Saudi Arabia)", "123456789.00", "14:26", "الأحد 27 ديسمبر 2026", "Sunday", "A4"),
    of("ar_AE", "Arabic (United Arab Emirates)", "123,456,789.00", "02:26 م", "27 ديس, 2026", "Saturday", "A4"),
    of("eu_ES", "Basque (Spain)", "123.456.789,00", "14:26", "ig., 2026.eko aberen 27a", "Monday", "A4"),
    of("bn_BD", "Bengali (Bangladesh)", "12,34,56,789.00", "02:26 অপরাহ্ণ", "27/12/26", "Friday", "A4"),
    of("bs_BA", "Bosnian (Bosnia and Herzegovina)", "123456789,00", "14:26", "27.12.2026", "Monday", "A4"),
    of("bg_BG", "Bulgarian (Bulgaria)", "123456789,00", "14:26", "27.12.2026", "Monday", "A4"),
    of("ca_ES", "Catalan (Spain)", "123.456.789,00", "14:26", "27/12/26", "Monday", "A4"),
    of("zh_CN", "Chinese (China)", "123,456,789.00", "14时26分", "2026年12月27日", "Monday", "A4"),
    of("zh_HK", "Chinese (Hong Kong)", "123,456,789.00", "下午 02時26分", "2026年12月27日 星期日", "Sunday", "A4"),
    of("zh_TW", "Chinese (Taiwan)", "123,456,789.00", "14時26分", "西元2026年12月27日", "Sunday", "A4"),
    of("hr_HR", "Croatian (Croatia)", "123.456.789,00", "14:26", "27.12.2026", "Monday", "A4"),
    of("cs_CZ", "Czech (Czechia)", "123 456 789,00", "14:26", "27.12.2026", "Monday", "A4"),
    of("da_DK", "Danish (Denmark)", "123.456.789,00", "14:26", "27-12-2026", "Monday", "A4"),
    of("nl_BE", "Dutch (Belgium)", "123.456.789,00", "14:26", "27-12-26", "Monday", "A4"),
    of("nl_NL", "Dutch (Netherlands)", "123.456.789,00", "14:26", "27-12-26", "Monday", "A4"),
    of("en_AU", "English (Australia)", "123,456,789.00", "14:26", "27/12/26", "Monday", "A4"),
    of("en_CA", "English (Canada)", "123,456,789.00", "02:26 PM", "2026-12-27", "Sunday", "Letter"),
    of("en_DK", "English (Denmark)", "123.456.789,00", "14:26", "2026-12-27", "Monday", "A4"),
    of("en_IN", "English (India)", "12,34,56,789.00", "02:26 PM", "27/12/26", "Sunday", "A4"),
    of("en_IE", "English (Ireland)", "123,456,789.00", "14:26", "27/12/26", "Monday", "A4"),
    of("en_NZ", "English (New Zealand)", "123,456,789.00", "14:26", "27/12/26", "Monday", "A4"),
    of("en_ZA", "English (South Africa)", "123,456,789.00", "14:26", "27/12/2026", "Sunday", "A4"),
    of("en_GB", "English (United Kingdom)", "123,456,789.00", "14:26", "27/12/26", "Monday", "A4"),
    of("en_US", "English (United States)", "123,456,789.00", "02:26 PM", "12/27/2026", "Sunday", "Letter"),
    of("eo", "Esperanto", "123456789,00", "14:26", "2026-12-27", "Monday", "A4"),
    of("et_EE", "Estonian (Estonia)", "123 456 789,00", "14:26", "27.12.2026", "Monday", "A4"),
    of("fi_FI", "Finnish (Finland)", "123 456 789,00", "14.26", "27.12.2026", "Monday", "A4"),
    of("fr_BE", "French (Belgium)", "123.456.789,00", "14:26", "27/12/26", "Monday", "A4"),
    of("fr_CA", "French (Canada)", "123 456 789,00", "14:26", "2026-12-27", "Sunday", "Letter"),
    of("fr_FR", "French (France)", "123 456 789,00", "14:26", "27/12/2026", "Monday", "A4"),
    of("fr_LU", "French (Luxembourg)", "123 456 789,00", "14:26", "27.12.2026", "Monday", "A4"),
    of("fr_CH", "French (Switzerland)", "123’456’789.00", "14:26", "27. 12. 26", "Monday", "A4"),
    of("gl_ES", "Galician (Spain)", "123456789,00", "14:26", "27/12/26", "Monday", "A4"),
    of("ka_GE", "Georgian (Georgia)", "123.456.789,00", "14:26", "12/27/2026", "Monday", "A4"),
    of("de_AT", "German (Austria)", "123.456.789,00", "14:26", "2026-12-27", "Monday", "A4"),
    of("de_BE", "German (Belgium)", "123.456.789,00", "14:26", "2026-12-27", "Monday", "A4"),
    of("de_DE", "German (Germany)", "123.456.789,00", "14:26", "27.12.2026", "Monday", "A4"),
    of("de_LU", "German (Luxembourg)", "123.456.789,00", "14:26", "2026-12-27", "Monday", "A4"),
    of("de_CH", "German (Switzerland)", "123’456’789.00", "14:26", "27.12.2026", "Monday", "A4"),
    of("el_CY", "Greek (Cyprus)", "123456789,00", "02:26 μμ", "27/12/2026", "Monday", "A4"),
    of("el_GR", "Greek (Greece)", "123456789,00", "14:26", "27/12/2026", "Monday", "A4"),
    of("he_IL", "Hebrew (Israel)", "123,456,789.00", "14:26", "27/12/26", "Sunday", "A4"),
    of("hi_IN", "Hindi (India)", "123,456,789.00", "02:26 अपराह्न", "27/12/26", "Sunday", "A4"),
    of("hu_HU", "Hungarian (Hungary)", "123.456.789,00", "14:26", "2026-12-27", "Monday", "A4"),
    of("is_IS", "Icelandic (Iceland)", "123.456.789,00", "14:26", "sun 27.des 2026", "Monday", "A4"),
    of("id_ID", "Indonesian (Indonesia)", "123.456.789,00", "14:26", "27/12/26", "Sunday", "A4"),
    of("ga_IE", "Irish (Ireland)", "123,456,789.00", "14:26", "27/12/26", "Monday", "A4"),
    of("it_IT", "Italian (Italy)", "123.456.789,00", "14:26", "27/12/2026", "Monday", "A4"),
    of("it_CH", "Italian (Switzerland)", "123’456’789.00", "14:26", "27.12.2026", "Monday", "A4"),
    of("ja_JP", "Japanese (Japan)", "123,456,789.00", "14時26分", "2026年12月27日", "Sunday", "A4"),
    of("kk_KZ", "Kazakh (Kazakhstan)", "123 456 789,00", "14:26", "27.12.2026", "Monday", "A4"),
    of("ko_KR", "Korean (South Korea)", "123,456,789.00", "14시 26분", "2026년 12월 27일", "Sunday", "A4"),
    of("lv_LV", "Latvian (Latvia)", "123 456 789,00", "14:26", "2026.12.27.", "Monday", "A4"),
    of("lt_LT", "Lithuanian (Lithuania)", "123.456.789,00", "14:26", "2026-12-27", "Monday", "A4"),
    of("mk_MK", "Macedonian (Macedonia)", "123 456 789,00", "14:26", "27.12.2026", "Monday", "A4"),
    of("ms_MY", "Malay (Malaysia)", "123,456,789.00", "14:26", "Ahad 27 Dis 2026", "Monday", "A4"),
    of("mt_MT", "Maltese (Malta)", "123,456,789.00", "14:26", "il-Ħadd, 27 ta Diċ, 2026", "Sunday", "A4"),
    of("nb_NO", "Norwegian (Norway)", "123 456 789,00", "kl. 14.26", "27. des. 2026", "Monday", "A4"),
    of("nn_NO", "Norwegian Nynorsk (Norway)", "123 456 789,00", "kl. 14.26", "27. des. 2026", "Monday", "A4"),
    of("fa_IR", "Persian (Iran)", "123,456,789.00", "۱۴:۲۶", "۱۴۰۵/۱۰/۶", "Saturday", "A4"),
    of("pl_PL", "Polish (Poland)", "123 456 789,00", "14:26", "27.12.2026", "Monday", "A4"),
    of("pt_BR", "Portuguese (Brazil)", "123.456.789,00", "14:26", "27/12/2026", "Sunday", "A4"),
    of("pt_PT", "Portuguese (Portugal)", "123456789,00", "14:26", "27/12/2026", "Monday", "A4"),
    of("ro_RO", "Romanian (Romania)", "123.456.789,00", "14:26", "27.12.2026", "Monday", "A4"),
    of("ru_RU", "Russian (Russia)", "123 456 789,00", "14:26", "27.12.2026", "Monday", "A4"),
    of("sr_RS", "Serbian (Serbia)", "123456789,00", "14:26", "27.12.2026.", "Monday", "A4"),
    of("sk_SK", "Slovak (Slovakia)", "123 456 789,00", "14:26", "27.12.2026", "Monday", "A4"),
    of("sl_SI", "Slovenian (Slovenia)", "123456789,00", "14:26", "27. 12. 2026", "Monday", "A4"),
    of("es_AR", "Spanish (Argentina)", "123.456.789,00", "14:26", "27/12/26", "Sunday", "A4"),
    of("es_CL", "Spanish (Chile)", "123.456.789,00", "14:26", "27/12/26", "Monday", "Letter"),
    of("es_CO", "Spanish (Colombia)", "123.456.789,00", "14:26", "27/12/26", "Sunday", "Letter"),
    of("es_MX", "Spanish (Mexico)", "123 456 789.00", "14:26", "27/12/26", "Sunday", "Letter"),
    of("es_PE", "Spanish (Peru)", "123.456.789,00", "14:26", "27/12/26", "Sunday", "A4"),
    of("es_ES", "Spanish (Spain)", "123.456.789,00", "14:26", "27/12/26", "Monday", "A4"),
    of("sv_FI", "Swedish (Finland)", "123 456 789,00", "14.26", "27.12.2026", "Monday", "A4"),
    of("sv_SE", "Swedish (Sweden)", "123 456 789,00", "14:26", "2026-12-27", "Monday", "A4"),
    of("ta_IN", "Tamil (India)", "12,34,56,789.00", "மாலை 02:26", "27/12/26", "Sunday", "A4"),
    of("th_TH", "Thai (Thailand)", "123,456,789.00", "14:26", "27/12/2569", "Sunday", "A4"),
    of("tr_TR", "Turkish (Turkey)", "123.456.789,00", "14:26", "27-12-2026", "Monday", "A4"),
    of("uk_UA", "Ukrainian (Ukraine)", "123 456 789,00", "14:26", "27.12.26", "Monday", "A4"),
    of("ur_PK", "Urdu (Pakistan)", "123,456,789.00", "14:26", "27/12/2026", "Sunday", "A4"),
    of("uz_UZ", "Uzbek (Uzbekistan)", "123 456 789,00", "14:26", "27/12/26", "Monday", "A4"),
    of("vi_VN", "Vietnamese (Vietnam)", "123.456.789,00", "14:26", "27/12/2026", "Monday", "A4"),
    of("cy_GB", "Welsh (United Kingdom)", "123,456,789.00", "14:26", "27.12.26", "Monday", "A4"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_is_there_once_and_can_be_in_a_profile() {
        let names: std::collections::BTreeSet<&str> = LOCALES.iter().map(|one| one.name).collect();
        assert_eq!(names.len(), LOCALES.len());
        assert!(LOCALES.is_sorted_by_key(|locale| locale.name));
        for locale in LOCALES {
            let setup = format!(
                r#"{{"schema":1,"name":"a","build":"1","system":{{"formats":"{}"}}}}"#,
                locale.code()
            );
            let setup: doma_profile::Setup = serde_json::from_str(&setup).unwrap();
            assert_eq!(
                position(&setup.system.formats.unwrap()),
                position(locale.id)
            );
        }
        assert_eq!(name("de_AT.UTF-8"), "German (Austria)");
        assert_eq!(name("tlh_XX"), "tlh_XX");
    }
}
