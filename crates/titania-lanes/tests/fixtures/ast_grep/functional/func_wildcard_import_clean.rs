use std::collections::HashMap;

pub fn index_names(names: &[&str]) -> HashMap<String, usize> {
    names.iter().enumerate().map(|(i, name)| ((*name).to_owned(), i)).collect()
}
