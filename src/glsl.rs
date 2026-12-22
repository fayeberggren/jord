//! Reads the shaders' source, so that tests can compare it with the Rust code that has to
//! agree with it.

const SOURCES: &[&str] = &[
    include_str!("../shaders/world.glsl"),
    include_str!("../shaders/beams.glsl"),
    include_str!("../shaders/edges.glsl"),
    include_str!("../shaders/openness.glsl"),
    include_str!("../shaders/trace_edges.comp"),
    include_str!("../shaders/inspect.comp"),
];

/// The value of a shader's constant: a number, or products and quotients of numbers and
/// other constants.
pub fn constant(name: &str) -> f64 {
    let start = format!(" {name} = ");
    let value = (SOURCES.iter().flat_map(|source| source.lines()))
        .filter(|line| line.starts_with("const "))
        .find_map(|line| line.split_once(&start)?.1.split_once(';'))
        .unwrap_or_else(|| panic!("no shader has a constant {name}"))
        .0;
    evaluate(value)
}

fn evaluate(expression: &str) -> f64 {
    let expression = expression.trim();
    if let Some((left, right)) = expression.rsplit_once(" * ") {
        return evaluate(left) * evaluate(right);
    }
    if let Some((left, right)) = expression.rsplit_once(" / ") {
        return evaluate(left) / evaluate(right);
    }
    if expression.starts_with(char::is_alphabetic) {
        return constant(expression);
    }
    let digits = expression.trim_end_matches('u');
    match digits.strip_prefix("0x") {
        Some(digits) => u32::from_str_radix(digits, 16).expect("a number").into(),
        None => digits.parse().expect("a number"),
    }
}

/// Fields and their offsets in bytes, then the size of all of them.
pub type Layout = (Vec<(String, usize)>, usize);

/// The scalar layout of a shader's struct or buffer. A last array without a length adds
/// nothing to the size.
pub fn layout(name: &str) -> Layout {
    let (fields, size, _) = measured(name);
    (fields, size)
}

fn measured(name: &str) -> (Vec<(String, usize)>, usize, usize) {
    let heads = [format!("struct {name} {{"), format!(" buffer {name} {{")];
    let body = (SOURCES.iter())
        .find_map(|source| {
            let after = heads.iter().find_map(|head| source.split_once(head))?.1;
            Some(after.split_once('}').expect("the end of a struct").0)
        })
        .unwrap_or_else(|| panic!("no shader has a struct {name}"));
    let (mut fields, mut size, mut alignment) = (Vec::new(), 0usize, 1);
    for line in body.lines() {
        let code = line.split("//").next().unwrap_or_default();
        for declaration in code
            .split(';')
            .map(str::trim)
            .filter(|code| !code.is_empty())
        {
            let (kind, field) = declaration.split_once(' ').expect("a type and a name");
            let (width, align) = size_and_alignment(kind);
            let (field, count) = match field.split_once('[') {
                None => (field, 1),
                Some((field, "]")) => (field, 0),
                Some((field, count)) => (field, evaluate(count.trim_end_matches(']')) as usize),
            };
            size = size.next_multiple_of(align);
            fields.push((field.to_owned(), size));
            size += width * count;
            alignment = alignment.max(align);
        }
    }
    (fields, size.next_multiple_of(alignment), alignment)
}

fn size_and_alignment(kind: &str) -> (usize, usize) {
    match kind {
        "int" | "uint" | "float" => (4, 4),
        "vec2" | "uvec2" => (8, 4),
        "vec3" | "ivec3" | "uvec3" => (12, 4),
        "uint64_t" | "Frame" | "Results" | "Table" => (8, 8),
        name => {
            let (_, size, alignment) = measured(name);
            (size, alignment)
        }
    }
}

/// The named fields of a Rust struct and their offsets, as in [`Layout`].
macro_rules! fields {
    ($struct:ty: $($field:ident),+ $(,)?) => {
        vec![$((stringify!($field).to_owned(), std::mem::offset_of!($struct, $field))),+]
    };
}
pub(crate) use fields;
