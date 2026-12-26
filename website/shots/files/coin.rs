    let coin = Circle { center: corner, radius: 11.6 };
    println!("A coin there: {:.1} mm², covers the origin: {}", coin.area(), coin.contains(Point::ORIGIN));
