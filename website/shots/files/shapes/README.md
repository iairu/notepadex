# Shapes

A small library for the shapes on a page.

## To do

- [x] Points and polygons
- [x] Area and perimeter
- [ ] Circles and curves
- [ ] Export to SVG

| Shape     | Corners | Area      |
| --------- | ------: | --------- |
| A4 sheet  |       4 | 62,370 mm² |
| Bank card |       4 | 4,622 mm² |

> Sizes are in **mm**, see [`geometry.rs`](src/geometry.rs).

```rust
let card = Polygon::rectangle(85.6, 54.0);
```
