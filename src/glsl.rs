//! Reads the shaders' source, so that tests can compare it with the Rust code that has to
//! agree with it. Every function is O(length of the source).

const SOURCES: &[&str] = &[
    include_str!("../shaders/world.glsl"),
    include_str!("../shaders/rays.glsl"),
    include_str!("../shaders/beams.glsl"),
    include_str!("../shaders/lists.glsl"),
    include_str!("../shaders/image.glsl"),
    include_str!("../shaders/openness.glsl"),
    include_str!("../shaders/lighting.glsl"),
    include_str!("../shaders/material.glsl"),
    include_str!("../shaders/relief.glsl"),
    include_str!("../shaders/sky.glsl"),
    include_str!("../shaders/galaxy.glsl"),
    include_str!("../shaders/contents.glsl"),
    include_str!("../shaders/gas.glsl"),
    include_str!("../shaders/glow.glsl"),
    include_str!("../shaders/bricks.glsl"),
    include_str!("../shaders/inspect.comp"),
];

/// Checks the values of shaders' constants: numbers, or products and quotients of numbers
/// and other constants.
pub fn assert_constants(expected: &[(&str, f64)]) {
    for (name, value) in expected {
        assert_eq!(constant(name), *value, "{name}");
    }
}

/// The values of a constant array of numbers.
pub fn constant_array(name: &str) -> Vec<f64> {
    constant_list(&format!("\nconst float {name}["), "](")
}

/// The components of a constant vector or matrix.
pub fn constant_vector(name: &str) -> Vec<f64> {
    let starts = |kind: &&str| {
        let start = format!("\nconst {kind} {name} = ");
        SOURCES.iter().any(|source| source.contains(&start))
    };
    let kind = (["vec2", "vec3", "vec4", "mat3"]
        .iter()
        .find(|kind| starts(kind)))
    .unwrap_or_else(|| panic!("no constant vector is called {name}"));
    constant_list(&format!("\nconst {kind} {name} = "), &format!("{kind}("))
}

fn constant_list(start: &str, opening: &str) -> Vec<f64> {
    let (_, after) = (SOURCES.iter())
        .find_map(|source| source.split_once(start))
        .unwrap_or_else(|| panic!("no constant list starts with {start}"));
    let (_, values) = after.split_once(opening).expect("a list of values");
    let (values, _) = values.split_once(");").expect("the end of the list");
    values.split(',').map(evaluate).collect()
}

fn constant(name: &str) -> f64 {
    let start = format!(" {name} = ");
    let values: Vec<_> = (SOURCES.iter().flat_map(|source| source.lines()))
        .filter(|line| line.starts_with("const "))
        .filter_map(|line| Some(line.split_once(&start)?.1.split_once(';')?.0))
        .collect();
    let [value] = values[..] else {
        panic!("{} constants are called {name}", values.len());
    };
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

#[derive(Debug, PartialEq, Eq)]
pub struct Field {
    pub name: String,
    /// In bytes.
    pub offset: usize,
    /// The Rust type of its numbers, or `struct`.
    pub element: &'static str,
}

/// The fields of a shader's struct or buffer in scalar layout, and the size of all of
/// them. A last array without a length adds nothing to the size.
pub fn layout(name: &str) -> (Vec<Field>, usize) {
    let (fields, size, _) = measured(name);
    (fields, size)
}

fn measured(name: &str) -> (Vec<Field>, usize, usize) {
    let heads = [
        format!("struct {name} {{"),
        format!(" buffer {name} {{"),
        format!(" uniform {name} {{"),
    ];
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
            // What a shader may do with a field does not change where it is.
            let declaration = declaration.trim_start_matches("drawn_access ");
            let (kind, field) = declaration.split_once(' ').expect("a type and a name");
            let (width, align, element) = size_alignment_and_element(kind);
            let (field, count) = match field.split_once('[') {
                None => (field, 1),
                Some((field, "]")) => (field, 0),
                Some((field, count)) => (field, evaluate(count.trim_end_matches(']')) as usize),
            };
            size = size.next_multiple_of(align);
            fields.push(Field {
                name: field.to_owned(),
                offset: size,
                element,
            });
            size += width * count;
            alignment = alignment.max(align);
        }
    }
    (fields, size.next_multiple_of(alignment), alignment)
}

fn size_alignment_and_element(kind: &str) -> (usize, usize, &'static str) {
    match kind {
        "int" => (4, 4, "i32"),
        "uint" => (4, 4, "u32"),
        "float" => (4, 4, "f32"),
        "vec2" => (8, 4, "f32"),
        // Shaders split masks of 64 bits.
        "uvec2" => (8, 4, "u64"),
        "ivec3" => (12, 4, "i32"),
        "uvec3" => (12, 4, "u32"),
        "vec3" => (12, 4, "f32"),
        "vec4" => (16, 4, "f32"),
        "uvec4" => (16, 4, "u32"),
        "mat3" => (36, 4, "f32"),
        "uint64_t" | "Frame" | "Results" | "Table" | "Dots" | "Gas" | "TilesGas" | "Listed" => {
            (8, 8, "u64")
        }
        name => {
            let (_, size, alignment) = measured(name);
            (size, alignment, "struct")
        }
    }
}

/// As in [`Field::element`], of the field that a function returns.
pub fn element<S, F>(_: fn(&S) -> &F) -> &'static str {
    let name = std::any::type_name::<F>().trim_start_matches('[');
    let name = name.split_once(';').map_or(name, |(element, _)| element);
    if name.contains("::") { "struct" } else { name }
}

/// The named fields of a Rust struct, as [`layout`] returns them.
macro_rules! fields {
    ($struct:ty: $($field:ident),+ $(,)?) => {
        vec![$(crate::glsl::Field {
            name: stringify!($field).to_owned(),
            offset: std::mem::offset_of!($struct, $field),
            element: crate::glsl::element(|all: &$struct| &all.$field),
        }),+]
    };
}
pub(crate) use fields;
