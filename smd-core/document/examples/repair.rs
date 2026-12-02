fn main() {
    let path = std::env::args().nth(1).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    let repairs = smd_document::repair::suggest_repairs(&text);
    for r in &repairs { eprintln!("[{}] {:?}\n   -> {:?}", r.reason, r.before, r.after); }
    eprintln!("{} repairs", repairs.len());
    print!("{}", smd_document::repair::apply_repairs(&text, &repairs));
}
