const sheet = { name: 'A4 sheet', width: 210, height: 297, tags: ['paper', 'printed'], corners: [[0, 0], [210, 0], [210, 297], [0, 297]] };
function area(shape) { const { width, height } = shape; return width * height }
console.log(area(sheet))
