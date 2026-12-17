// Разовая проверка кеша на реальном файле learned_commands.json.
fn main() {
    let probes = [
        "расскажи анекдот",
        "расскажи",
        "включи песню экспонат в яндекс музыки от миа бойка",
        "открой главную страницу",
        "сверни эпстор",
        "открой яндекс музыку",
    ];
    for phrase in probes {
        match jarvis_core::learned::lookup(phrase) {
            Some(calls) => {
                let names: Vec<String> = calls
                    .iter()
                    .map(jarvis_core::tools::tool_name_public)
                    .collect();
                println!("{phrase} -> СРАБОТАЛО: {names:?}");
            }
            None => println!("{phrase} -> кеш молчит (обычный путь)"),
        }
    }
}
