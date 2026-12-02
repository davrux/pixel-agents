//! Prints the operators of a .tflite model (the tool used to find the custom op for `segment`).
//! `cargo run -p pa-media --features segment --example dump_tflite -- path/to/model.tflite`
use tract_tflite::tflite::root_as_model;

fn main() {
    let path = std::env::args().nth(1).expect("model path");
    let bytes = std::fs::read(path).unwrap();
    let m = root_as_model(&bytes).unwrap();
    let codes = m.operator_codes().unwrap();
    let sg = m.subgraphs().unwrap().get(0);
    let tensors = sg.tensors().unwrap();
    println!(
        "inputs {:?} outputs {:?}",
        sg.inputs().unwrap().iter().collect::<Vec<_>>(),
        sg.outputs().unwrap().iter().collect::<Vec<_>>()
    );
    let ops = sg.operators().unwrap();
    println!(
        "{} operators, {} tensors, {} buffers",
        ops.len(),
        tensors.len(),
        m.buffers().unwrap().len()
    );
    for (i, op) in ops.iter().enumerate() {
        let c = codes.get(op.opcode_index() as usize);
        let name = if c.builtin_code() == tract_tflite::tflite::BuiltinOperator::CUSTOM {
            format!("CUSTOM {}", c.custom_code().unwrap_or("?"))
        } else {
            format!("{:?}", c.builtin_code())
        };
        let shape = |t: i32| {
            if t < 0 {
                "-".to_string()
            } else {
                format!(
                    "{:?}",
                    tensors
                        .get(t as usize)
                        .shape()
                        .map(|s| s.iter().collect::<Vec<_>>())
                )
            }
        };
        let ins: Vec<String> = op
            .inputs()
            .unwrap()
            .iter()
            .map(|t| format!("{t}{}", shape(t)))
            .collect();
        let outs: Vec<String> = op
            .outputs()
            .unwrap()
            .iter()
            .map(|t| format!("{t}{}", shape(t)))
            .collect();
        if i < 6 || i > ops.len().saturating_sub(8) || name.starts_with("CUSTOM") {
            println!("{i:3} {name:30} in {ins:?} out {outs:?}");
        }
    }
}
