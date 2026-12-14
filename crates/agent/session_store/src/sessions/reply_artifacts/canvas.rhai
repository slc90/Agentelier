fn series(index) {
    let colors = ["lavender", "pink", "mint", "gold"];
    colors[index % colors.len()]
}

fn canvas2d(x, y) {
    #{kind: "canvas2d", x: x, y: y, items: []}
}

fn curve(points, color) {
    this.items.push(#{id: "curve" + this.items.len(), color: color,
        geometry: #{kind: "path", points: points}});
}

fn grid(columns, rows) {
    if columns < 1 || rows < 1 { throw "Grid divisions must be positive"; }
    let x = this.x;
    let y = this.y;
    let dx = (x[1] - x[0]).to_float() / columns;
    let dy = (y[1] - y[0]).to_float() / rows;
    for i in 1..columns {
        let at = x[0] + dx * i;
        this.items.push(#{id: "grid.x" + i, color: "grid",
            geometry: #{kind: "line", from: [at,y[0]], to: [at,y[1]], width: 1.0}});
    }
    for i in 1..rows {
        let at = y[0] + dy * i;
        this.items.push(#{id: "grid.y" + i, color: "grid",
            geometry: #{kind: "line", from: [x[0],at], to: [x[1],at], width: 1.0}});
    }
}

fn grid() { this.grid(16, 8); }

fn axes() {
    let x = this.x;
    let y = this.y;
    if y[0] <= 0 && y[1] >= 0 {
        this.items.push(#{id: "axis.x", color: "muted",
            geometry: #{kind: "line", from: [x[0],0], to: [x[1],0], width: 1.5}});
    }
    if x[0] <= 0 && x[1] >= 0 {
        this.items.push(#{id: "axis.y", color: "muted",
            geometry: #{kind: "line", from: [0,y[0]], to: [0,y[1]], width: 1.5}});
    }
}

fn node(label, x, y, size) {
    let id = "node" + this.items.len();
    this.items.push(#{id: id, geometry: #{kind: "node", center: [x,y], size: size}});
    this.items.push(#{id: id + ".label", geometry: #{kind: "text", at: [x,y], content: label}});
}

fn node(label, x, y) {
    this.node(label, x, y, [(this.x[1]-this.x[0])*0.22, (this.y[1]-this.y[0])*0.16]);
}

fn arrow(a, b) { this.arrow_path([a, b]); }

fn arrow(a, control, b) {
    let points = [a];
    let segments = 24;
    for i in 1..segments {
        let t = i.to_float() / segments;
        let u = 1.0 - t;
        points.push([u*u*a[0] + 2.0*t*u*control[0] + t*t*b[0],
                     u*u*a[1] + 2.0*t*u*control[1] + t*t*b[1]]);
    }
    points.push(b);
    this.arrow_path(points);
}

fn arrow_path(points) {
    let a = points[-2];
    let b = points[-1];
    let sx = (this.x[1]-this.x[0]).to_float() / 512.0;
    let sy = (this.y[1]-this.y[0]).to_float() / 256.0;
    let dx = (b[0]-a[0]) / sx;
    let dy = (b[1]-a[1]) / sy;
    let distance = sqrt(dx*dx + dy*dy);
    if distance == 0.0 { throw "Arrow endpoints must differ"; }
    let head = min(9.0, distance * 0.4);
    let ux = dx * head / distance;
    let uy = dy * head / distance;
    this.curve(points, "lavender");
    this.curve([[b[0]-(ux+uy*0.5)*sx,b[1]-(uy-ux*0.5)*sy], b,
                [b[0]-(ux-uy*0.5)*sx,b[1]-(uy+ux*0.5)*sy]], "lavender");
}

fn ease(t) {
    let u = max(0.0, min(1.0, t.to_float()));
    u*u*(3.0-2.0*u)
}
