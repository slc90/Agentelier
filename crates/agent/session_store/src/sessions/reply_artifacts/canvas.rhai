fn series(index) {
    let colors = ["lavender", "pink", "mint", "gold"];
    colors[index % colors.len()]
}

fn canvas2d(x, y) {
    #{kind: "canvas2d", x: x, y: y, items: []}
}

fn canvas3d() {
    #{kind: "canvas3d", items: []}
}

private fn push_shape(geometry, color) {
    let item = #{id: geometry.kind + this.items.len(), geometry: geometry};
    if color != () { item.color = color; }
    this.items.push(item);
}

fn point(at) { this.push_shape(#{kind: "point", at: at}, ()); }
fn point(at_or_x, color_or_y) {
    if type_of(at_or_x) == "array" {
        this.push_shape(#{kind: "point", at: at_or_x}, color_or_y);
    } else {
        this.point([at_or_x,color_or_y]);
    }
}
fn point(x, y, color) { this.point([x,y], color); }

fn line(a, b) { this.line(a, b, ()); }
fn line(a, b, color) {
    this.push_shape(#{kind: "line", from: a, to: b}, color);
}

fn path(points) { this.path(points, ()); }
fn path(points, color) {
    this.push_shape(#{kind: "path", points: points}, color);
}

fn curve(points) { this.curve(points, "lavender"); }
fn curve(points, color) {
    this.items.push(#{id: "curve" + this.items.len(), color: color,
        geometry: #{kind: "path", points: points}});
}

fn circle(center, radius) { this.circle(center, radius, ()); }
fn circle(center_or_x, radius_or_y, color_or_radius) {
    if type_of(center_or_x) == "array" {
        this.push_shape(#{kind: "circle", center: center_or_x, radius: radius_or_y}, color_or_radius);
    } else {
        this.circle([center_or_x,radius_or_y], color_or_radius);
    }
}
fn circle(x, y, radius, color) { this.circle([x,y], radius, color); }

fn ellipse(center, radii) { this.ellipse(center, radii, ()); }
fn ellipse(center, radii, color) {
    this.push_shape(#{kind: "ellipse", center: center, radii: radii}, color);
}

fn rectangle(center, size) { this.rectangle(center, size, ()); }
fn rectangle(center, size, color) {
    this.push_shape(#{kind: "rectangle", center: center, size: size}, color);
}

fn mesh(vertices, triangles) { this.mesh(vertices, triangles, ()); }
fn mesh(vertices, triangles, color) {
    this.push_shape(#{kind: "mesh", vertices: vertices, triangles: triangles}, color);
}

fn label(content, at) { this.label(content, at, ()); }
fn label(content, at, color) {
    this.push_shape(#{kind: "label", at: at, content: content}, color);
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

fn text(label, x, y) { this.text(label, x, y, ()); }
fn text(label, x, y, color) {
    this.push_shape(#{kind: "text", at: [x,y], content: label}, color);
}

fn arrow(a, b) { this.arrow(a, b, "lavender"); }

fn arrow(a, b, end_or_color) {
    if this.kind == "canvas3d" {
        this.push_shape(#{kind: "arrow", from: a, to: b}, end_or_color);
    } else if type_of(end_or_color) == "array" {
        this.arrow(a, b, end_or_color, "lavender");
    } else if type_of(end_or_color) == "string" {
        this.arrow_path([a,b], end_or_color);
    } else {
        throw "Use arrow(start, end, color) or arrow(start, control, end) with [x,y] points";
    }
}

fn arrow(a, control, b, color) {
    let points = [a];
    let segments = 24;
    for i in 1..segments {
        let t = i.to_float() / segments;
        let u = 1.0 - t;
        points.push([u*u*a[0] + 2.0*t*u*control[0] + t*t*b[0],
                     u*u*a[1] + 2.0*t*u*control[1] + t*t*b[1]]);
    }
    points.push(b);
    this.arrow_path(points, color);
}

fn arrow_path(points) { this.arrow_path(points, "lavender"); }
fn arrow_path(points, color) {
    if points.len() < 2 { throw "An arrow path needs at least two points"; }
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
    this.curve(points, color);
    this.curve([[b[0]-(ux+uy*0.5)*sx,b[1]-(uy-ux*0.5)*sy], b,
                [b[0]-(ux-uy*0.5)*sx,b[1]-(uy+ux*0.5)*sy]], color);
}

fn ease(t) {
    let u = max(0.0, min(1.0, t.to_float()));
    u*u*(3.0-2.0*u)
}
