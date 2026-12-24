//! What a customer ordered.

pub struct Item {
    pub name: String,
    pub price: f64,
    pub count: u32,
}

fn total(items: &[Item]) -> f64 {
    let mut total = 0.0;
    for item in items {
        total += item.price * f64::from(item.count);
    }
    total
}

fn main() {
    let items = vec![
        Item { name: "Notebook".into(), price: 4.5, count: 3 },
        Item { name: "Pencil".into(), price: 1.2, count: 12 },
    ];
    println!("Total = {:.2}", total(&items));
}
