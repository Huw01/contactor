use serde_json::{Value, json};
use std::sync::OnceLock;

pub const USAGE: &str = "usage: contactor decode-vin <VIN> [<VIN> ...] [--json] | --self-test";
const TABLES_JSON: &str = include_str!("../../vehicles/vin-decoder.json");
const NA_WMIS: [&str; 3] = ["5YJ", "7SA", "7G2"];
const PLANTS_REPORTING_CALENDAR_BUILD_YEAR: [char; 2] = ['B', 'C'];
const VIN_ALPHABET: &str = "ABCDEFGHJKLMNPRSTUVWXYZ0123456789";

pub fn tables() -> &'static Value {
    static T: OnceLock<Value> = OnceLock::new();
    T.get_or_init(|| serde_json::from_str(TABLES_JSON).unwrap_or(Value::Null))
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Decoded {
    pub vin: String,
    pub valid_format: bool,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
    pub wmi: Option<String>,
    pub maker: Option<String>,
    pub model: Option<String>,
    pub body: Option<String>,
    pub restraint: Option<String>,
    pub fuel: Option<String>,
    pub chemistry_hint: Option<String>,
    pub fuel_confidence: Option<String>,
    pub motor: Option<String>,
    pub check_digit_expected: Option<String>,
    pub check_digit_valid: Option<bool>,
    pub check_digit_required: Option<bool>,
    pub year_code: Option<String>,
    pub year: Option<i64>,
    pub year_semantics: Option<String>,
    pub plant_code: Option<String>,
    pub plant: Option<String>,
    pub plant_confidence: Option<String>,
    pub serial: Option<String>,
}

impl Decoded {
    pub fn to_json(&self) -> Value {
        json!({
            "vin": self.vin, "valid_format": self.valid_format, "errors": self.errors, "warnings": self.warnings, "wmi": self.wmi, "maker": self.maker,
            "model": self.model, "body": self.body, "restraint": self.restraint, "fuel": self.fuel, "chemistry_hint": self.chemistry_hint,
            "fuel_confidence": self.fuel_confidence, "motor": self.motor, "check_digit_expected": self.check_digit_expected,
            "check_digit_valid": self.check_digit_valid, "check_digit_required": self.check_digit_required, "year_code": self.year_code, "year": self.year,
            "year_semantics": self.year_semantics, "plant_code": self.plant_code, "plant": self.plant, "plant_confidence": self.plant_confidence, "serial": self.serial,
        })
    }
}

fn s(v: &Value) -> Option<String> {
    v.as_str().map(str::to_string)
}

fn repr(c: char) -> String {
    format!("'{c}'")
}

pub fn check_digit(vin: &str, t: &Value) -> String {
    let p9 = &t["positions"]["9"];
    let weights = p9["weights"].as_array().cloned().unwrap_or_default();
    let total: i64 = vin
        .chars()
        .zip(weights.iter().filter_map(Value::as_i64))
        .map(|(ch, w)| {
            let v = ch.to_digit(10).map(i64::from).unwrap_or_else(|| p9["translit"][ch.to_string()].as_i64().unwrap_or(0));
            v * w
        })
        .sum();
    match total % 11 {
        10 => "X".into(),
        r => r.to_string(),
    }
}

pub fn with_check_digit(vin_without_check: &str, t: &Value) -> String {
    let v = format!("{}0{}", &vin_without_check[..8], &vin_without_check[9..]);
    format!("{}{}{}", &v[..8], check_digit(&v, t), &v[9..])
}

pub fn decode(raw: &str) -> Decoded {
    decode_with(raw, tables())
}

pub fn decode_with(raw: &str, t: &Value) -> Decoded {
    let vin = raw.trim().to_uppercase();
    let mut d = Decoded { vin: vin.clone(), valid_format: true, ..Default::default() };
    let n = vin.chars().count();
    if n != 17 {
        d.valid_format = false;
        d.errors.push(format!("length {n} != 17"));
        return d;
    }
    let mut bad: Vec<char> = vin.chars().filter(|c| !VIN_ALPHABET.contains(*c)).collect();
    bad.sort();
    bad.dedup();
    if !bad.is_empty() {
        d.valid_format = false;
        d.errors.push(format!("illegal characters: {}", bad.iter().collect::<String>()));
        return d;
    }
    let ch: Vec<char> = vin.chars().collect();
    let wmi = vin[..3].to_string();
    match t["wmi"].get(&wmi) {
        None => d.warnings.push(format!("WMI {wmi} is not a known Tesla WMI")),
        Some(w) => d.maker = s(&w["maker"]),
    }
    d.wmi = Some(wmi.clone());
    match t["models"].get(ch[3].to_string()) {
        None => d.warnings.push(format!("unknown line/series code {}", repr(ch[3]))),
        Some(m) => {
            let name = m["name"].as_str().unwrap_or("").to_string();
            d.model = Some(name.clone());
            if !m["wmi"].as_array().is_some_and(|a| a.iter().any(|x| x == wmi.as_str())) {
                d.warnings.push(format!("WMI {wmi} not expected for {name}"));
            }
            d.body = s(&m["pos5"][ch[4].to_string()]);
            d.restraint = s(&m["pos6"][ch[5].to_string()]);
            d.motor = s(&m["pos8"][ch[7].to_string()]);
            for (pos, val, label) in [(5, &d.body, "body"), (6, &d.restraint, "restraint"), (8, &d.motor, "motor")] {
                if val.is_none() {
                    d.warnings.push(format!("unknown {label} code {} at pos {pos} for {name}", repr(ch[pos - 1])));
                }
            }
        }
    }
    match t["pos7_fuel_battery"].get(ch[6].to_string()) {
        None => d.warnings.push(format!("unknown fuel code {}", repr(ch[6]))),
        Some(f) => {
            d.fuel = s(&f["meaning"]);
            d.chemistry_hint = s(&f["chemistry_hint"]);
            d.fuel_confidence = s(&f["confidence"]);
            if f["confidence"] != "official" {
                d.warnings.push(format!("pos 7 {} is not in any official Tesla/NHTSA filing", repr(ch[6])));
            }
        }
    }
    let expected = check_digit(&vin, t);
    let valid = expected == ch[8].to_string();
    let required = NA_WMIS.contains(&wmi.as_str());
    if !valid {
        let msg = format!("check digit {} != expected {expected}", ch[8]);
        if required {
            d.errors.push(msg);
        } else {
            d.warnings.push(format!("{msg} (not mandated outside North America)"));
        }
    }
    d.check_digit_expected = Some(expected);
    d.check_digit_valid = Some(valid);
    d.check_digit_required = Some(required);
    d.year_code = Some(ch[9].to_string());
    d.year = t["positions"]["10"]["table"][ch[9].to_string()].as_i64();
    if d.year.is_none() {
        d.warnings.push(format!("unknown model-year code {}", repr(ch[9])));
    }
    d.plant_code = Some(ch[10].to_string());
    match t["positions"]["11"]["table"].get(ch[10].to_string()) {
        None => d.warnings.push(format!("unknown plant code {}", repr(ch[10]))),
        Some(p) => {
            d.plant = s(&p["plant"]);
            d.plant_confidence = s(&p["confidence"]);
            if p["confidence"] != "official" {
                d.warnings.push(format!("plant {} is not in any official Tesla/NHTSA filing", repr(ch[10])));
            }
        }
    }
    if PLANTS_REPORTING_CALENDAR_BUILD_YEAR.contains(&ch[10]) {
        d.year_semantics = Some("calendar build year (Berlin/Shanghai)".into());
        d.warnings.push("pos 10 is the calendar build year for this plant, not necessarily the marketed model year".into());
    } else {
        d.year_semantics = Some("model year".into());
    }
    d.serial = Some(vin[11..].to_string());
    d
}

pub fn synthetic(prefix8: &str, year: char, plant: char) -> String {
    with_check_digit(&format!("{prefix8}0{year}{plant}000001"), tables())
}

type Check = Result<(), String>;

fn ensure(ok: bool, what: impl Into<String>) -> Check {
    if ok { Ok(()) } else { Err(what.into()) }
}

fn has(field: &Option<String>, needle: &str) -> bool {
    field.as_deref().is_some_and(|f| f.contains(needle))
}

fn eq(field: &Option<String>, want: &str) -> bool {
    field.as_deref() == Some(want)
}

fn berlin_model_y_lfp_2027() -> Check {
    let d = decode(&synthetic("XP7YGDFD", 'V', 'B'));
    ensure(d.check_digit_valid == Some(true), "check digit")?;
    ensure(eq(&d.wmi, "XP7") && eq(&d.model, "Model Y") && eq(&d.chemistry_hint, "LFP"), "wmi/model/chemistry")?;
    ensure(d.year == Some(2027) && eq(&d.plant_code, "B"), "year/plant")?;
    ensure(has(&d.plant, "Berlin") && has(&d.motor, "Single Motor"), "plant/motor")?;
    ensure(d.errors.is_empty(), format!("errors {:?}", d.errors))
}

fn literal_example_decodes_but_checksum_is_flagged() -> Check {
    let d = decode("XP7YGDFD0VB000001");
    ensure(eq(&d.model, "Model Y") && d.year == Some(2027), "model/year")?;
    ensure(d.check_digit_required == Some(false) && d.errors.is_empty(), "not required outside NA")?;
    ensure(d.warnings.iter().any(|w| w.contains("check digit")) == (d.check_digit_valid != Some(true)), "checksum warning")
}

fn berlin_calendar_year_warning() -> Check {
    let d = decode(&synthetic("XP7YGDEK", 'T', 'B'));
    ensure(d.year == Some(2026) && has(&d.year_semantics, "calendar build year") && has(&d.motor, "Dual Motor"), "berlin build year")
}

fn model_3_shanghai_lfp() -> Check {
    let d = decode(&synthetic("LRW3E7FA", 'T', 'C'));
    ensure(eq(&d.model, "Model 3") && eq(&d.plant_code, "C") && eq(&d.chemistry_hint, "LFP"), "model/plant/chemistry")?;
    ensure(eq(&d.body, "Sedan 4 DR / LHD"), "body")
}

fn model_3_fremont_na_check_digit_enforced() -> Check {
    let good = synthetic("5YJ3E1EA", 'R', 'F');
    ensure(decode(&good).year == Some(2024) && decode(&good).errors.is_empty(), "good vin")?;
    let flip = if &good[8..9] != "0" { "0" } else { "1" };
    let bad = format!("{}{flip}{}", &good[..8], &good[9..]);
    ensure(!decode(&bad).errors.is_empty(), "bad check digit must error in NA")
}

fn model_s_plaid() -> Check {
    let d = decode(&synthetic("5YJSA1E6", 'T', 'F'));
    ensure(eq(&d.model, "Model S") && d.year == Some(2026) && has(&d.motor, "Tri Motor"), "model s")
}

fn model_x_7sa() -> Check {
    let d = decode(&synthetic("7SAXCDE5", 'S', 'F'));
    ensure(eq(&d.model, "Model X") && d.year == Some(2025) && has(&d.motor, "Dual Motor"), "model x")?;
    ensure(d.warnings.is_empty(), format!("warnings {:?}", d.warnings))
}

fn model_y_austin_na_2027() -> Check {
    let d = decode(&synthetic("7SAYGDET", 'V', 'A'));
    ensure(eq(&d.model, "Model Y") && d.year == Some(2027) && eq(&d.plant_code, "A"), "model y austin")?;
    ensure(d.restraint.as_deref().is_some_and(|r| r.starts_with("Type 2")), "restraint")
}

fn cybertruck_7g2() -> Check {
    let d = decode(&synthetic("7G2CEHEE", 'T', 'A'));
    ensure(eq(&d.model, "Cybertruck") && eq(&d.plant_code, "A"), "cybertruck")?;
    ensure(has(&d.motor, "Triple Motor") && has(&d.restraint, "Class H") && d.errors.is_empty(), "motor/restraint/errors")
}

fn unverified_pos7_is_labelled() -> Check {
    let d = decode(&synthetic("XP7YGDHD", 'V', 'B'));
    ensure(eq(&d.fuel_confidence, "unverified") && d.warnings.iter().any(|w| w.contains("not in any official")), "unverified pos7")
}

fn unverified_plant_labelled() -> Check {
    let d = decode(&synthetic("5YJ3E1EA", 'S', 'P'));
    ensure(eq(&d.plant_confidence, "unverified"), "unverified plant")
}

fn model_year_table_iso3779() -> Check {
    let mt = tables()["positions"]["10"]["table"].as_object().cloned().unwrap_or_default();
    for (code, year) in [("R", 2024), ("S", 2025), ("T", 2026), ("V", 2027), ("W", 2028), ("A", 2010), ("9", 2039)] {
        ensure(mt.get(code).and_then(Value::as_i64) == Some(year), format!("year code {code}"))?;
    }
    ensure(mt.len() == 30, "30 year codes")?;
    ensure(!mt.keys().any(|k| "IOQUZ0".contains(k.as_str())), "forbidden year codes")
}

fn check_digit_known_vector() -> Check {
    ensure(check_digit("1M8GDM9AXKP042788", tables()) == "X", "known vector")
}

fn bad_input() -> Check {
    ensure(!decode("SHORT").valid_format && !decode("5YJ3E1EA0RFI00001").valid_format, "bad input rejected")
}

fn every_model_wmi_exists() -> Check {
    let t = tables();
    let models = t["models"].as_object().cloned().unwrap_or_default();
    for (line, m) in &models {
        for w in m["wmi"].as_array().cloned().unwrap_or_default() {
            ensure(w.as_str().is_some_and(|w| t["wmi"].get(w).is_some()), format!("{line} wmi {w}"))?;
        }
        for p in m["plants"].as_array().cloned().unwrap_or_default() {
            ensure(p.as_str().is_some_and(|p| t["positions"]["11"]["table"].get(p).is_some()), format!("{line} plant {p}"))?;
        }
    }
    Ok(())
}

pub fn vin_shaped_words(src: &str) -> Vec<&str> {
    src.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .filter(|w| w.len() == 17 && w.chars().all(|c| c.is_ascii_digit() || (c.is_ascii_uppercase() && !"IOQ".contains(c))))
        .collect()
}

fn decoder_never_contains_real_vin_shape_literals() -> Check {
    for w in vin_shaped_words(include_str!("vin.rs")) {
        if w.starts_with("1M8GDM9") {
            continue;
        }
        ensure(w.ends_with("000001") || w.ends_with("00001"), format!("VIN-shaped literal {w}"))?;
    }
    Ok(())
}

pub type Case = (&'static str, fn() -> Check);

pub const CASES: [Case; 16] = [
    ("berlin_model_y_lfp_2027", berlin_model_y_lfp_2027),
    ("literal_example_decodes_but_checksum_is_flagged", literal_example_decodes_but_checksum_is_flagged),
    ("berlin_calendar_year_warning", berlin_calendar_year_warning),
    ("model_3_shanghai_lfp", model_3_shanghai_lfp),
    ("model_3_fremont_na_check_digit_enforced", model_3_fremont_na_check_digit_enforced),
    ("model_s_plaid", model_s_plaid),
    ("model_x_7sa", model_x_7sa),
    ("model_y_austin_na_2027", model_y_austin_na_2027),
    ("cybertruck_7g2", cybertruck_7g2),
    ("unverified_pos7_is_labelled", unverified_pos7_is_labelled),
    ("unverified_plant_labelled", unverified_plant_labelled),
    ("model_year_table_iso3779", model_year_table_iso3779),
    ("check_digit_known_vector", check_digit_known_vector),
    ("bad_input", bad_input),
    ("every_model_wmi_exists", every_model_wmi_exists),
    ("decoder_never_contains_real_vin_shape_literals", decoder_never_contains_real_vin_shape_literals),
];

pub fn run_cli(args: &[String]) -> i32 {
    let vins: Vec<&String> = args.iter().filter(|a| a.as_str() != "--json").collect();
    if vins.is_empty() || vins.iter().any(|a| matches!(a.as_str(), "-h" | "--help")) {
        println!("{USAGE}");
        return 0;
    }
    if vins[0] == "--self-test" {
        let mut failed = 0;
        for (name, case) in CASES {
            match case() {
                Ok(()) => println!("PASS {name}"),
                Err(e) => {
                    failed += 1;
                    println!("FAIL {name}: {e}");
                }
            }
        }
        println!("SELF-TEST {}: {} tests, {failed} failures, 0 errors", if failed == 0 { "PASS" } else { "FAIL" }, CASES.len());
        return i32::from(failed != 0);
    }
    let decoded: Vec<Decoded> = vins.iter().map(|v| decode(v)).collect();
    let any_invalid = decoded.iter().any(|d| !d.valid_format || (d.check_digit_required == Some(true) && d.check_digit_valid == Some(false)));
    let out: Vec<Value> = decoded.iter().map(Decoded::to_json).collect();
    let doc = if out.len() == 1 { out[0].clone() } else { Value::Array(out) };
    let Ok(pretty) = serde_json::to_string_pretty(&doc) else { return 1 };
    for line in pretty.lines() {
        let indent = line.len() - line.trim_start_matches(' ').len();
        println!("{}{}", " ".repeat(indent / 2), &line[indent..]);
    }
     i32::from(any_invalid)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(name: &str) {
        let case = CASES.iter().find(|(n, _)| *n == name).map(|(_, f)| *f);
        assert!(case.is_some(), "no case {name}");
        if let Some(f) = case {
            assert_eq!(f(), Ok(()), "{name}");
        }
    }

    #[test]
    fn berlin_model_y_lfp_2027() {
        run("berlin_model_y_lfp_2027");
    }

    #[test]
    fn literal_example_decodes_but_checksum_is_flagged() {
        run("literal_example_decodes_but_checksum_is_flagged");
    }

    #[test]
    fn berlin_calendar_year_warning() {
        run("berlin_calendar_year_warning");
    }

    #[test]
    fn model_3_shanghai_lfp() {
        run("model_3_shanghai_lfp");
    }

    #[test]
    fn model_3_fremont_na_check_digit_enforced() {
        run("model_3_fremont_na_check_digit_enforced");
    }

    #[test]
    fn model_s_plaid() {
        run("model_s_plaid");
    }

    #[test]
    fn model_x_7sa() {
        run("model_x_7sa");
    }

    #[test]
    fn model_y_austin_na_2027() {
        run("model_y_austin_na_2027");
    }

    #[test]
    fn cybertruck_7g2() {
        run("cybertruck_7g2");
    }

    #[test]
    fn unverified_pos7_is_labelled() {
        run("unverified_pos7_is_labelled");
    }

    #[test]
    fn unverified_plant_labelled() {
        run("unverified_plant_labelled");
    }

    #[test]
    fn model_year_table_iso3779() {
        run("model_year_table_iso3779");
    }

    #[test]
    fn check_digit_known_vector() {
        run("check_digit_known_vector");
    }

    #[test]
    fn bad_input() {
        run("bad_input");
    }

    #[test]
    fn every_model_wmi_exists() {
        run("every_model_wmi_exists");
    }

    #[test]
    fn decoder_never_contains_real_vin_shape_literals() {
        run("decoder_never_contains_real_vin_shape_literals");
    }
}
