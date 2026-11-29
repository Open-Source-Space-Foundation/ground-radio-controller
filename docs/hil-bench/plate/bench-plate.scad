$fn = 64;
difference() {
  union() {
    linear_extrude(4.0) offset(r=3.0) offset(delta=-3.0) square([252.780,91.000]);
    translate([5.500,7.500,4.0]) cylinder(h=6.0, d=6.40);
    translate([5.500,30.500,4.0]) cylinder(h=6.0, d=6.40);
    translate([22.500,7.500,4.0]) cylinder(h=6.0, d=6.40);
    translate([22.500,30.500,4.0]) cylinder(h=6.0, d=6.40);
    translate([53.440,80.500,4.0]) cylinder(h=6.0, d=6.40);
    translate([42.190,80.500,4.0]) cylinder(h=6.0, d=6.40);
    translate([67.190,6.000,4.0]) cylinder(h=6.0, d=6.40);
    translate([42.190,6.000,4.0]) cylinder(h=6.0, d=6.40);
    translate([84.390,7.500,4.0]) cylinder(h=6.0, d=6.40);
    translate([84.390,30.500,4.0]) cylinder(h=6.0, d=6.40);
    translate([101.390,7.500,4.0]) cylinder(h=6.0, d=6.40);
    translate([101.390,30.500,4.0]) cylinder(h=6.0, d=6.40);
    translate([132.330,80.500,4.0]) cylinder(h=6.0, d=6.40);
    translate([121.080,80.500,4.0]) cylinder(h=6.0, d=6.40);
    translate([146.080,6.000,4.0]) cylinder(h=6.0, d=6.40);
    translate([121.080,6.000,4.0]) cylinder(h=6.0, d=6.40);
    translate([246.280,84.500,4.0]) cylinder(h=6.0, d=6.80);
    translate([246.280,26.500,4.0]) cylinder(h=6.0, d=6.80);
    translate([197.280,84.500,4.0]) cylinder(h=6.0, d=6.80);
    translate([197.280,26.500,4.0]) cylinder(h=6.0, d=6.80);
  }
  translate([5.500,7.500,4.500]) cylinder(h=6.500, d=3.2);
  translate([5.500,30.500,4.500]) cylinder(h=6.500, d=3.2);
  translate([22.500,7.500,4.500]) cylinder(h=6.500, d=3.2);
  translate([22.500,30.500,4.500]) cylinder(h=6.500, d=3.2);
  translate([53.440,80.500,4.500]) cylinder(h=6.500, d=3.2);
  translate([42.190,80.500,4.500]) cylinder(h=6.500, d=3.2);
  translate([67.190,6.000,4.500]) cylinder(h=6.500, d=3.2);
  translate([42.190,6.000,4.500]) cylinder(h=6.500, d=3.2);
  translate([84.390,7.500,4.500]) cylinder(h=6.500, d=3.2);
  translate([84.390,30.500,4.500]) cylinder(h=6.500, d=3.2);
  translate([101.390,7.500,4.500]) cylinder(h=6.500, d=3.2);
  translate([101.390,30.500,4.500]) cylinder(h=6.500, d=3.2);
  translate([132.330,80.500,4.500]) cylinder(h=6.500, d=3.2);
  translate([121.080,80.500,4.500]) cylinder(h=6.500, d=3.2);
  translate([146.080,6.000,4.500]) cylinder(h=6.500, d=3.2);
  translate([121.080,6.000,4.500]) cylinder(h=6.500, d=3.2);
  translate([246.280,84.500,4.500]) cylinder(h=6.500, d=3.6);
  translate([246.280,26.500,4.500]) cylinder(h=6.500, d=3.6);
  translate([197.280,84.500,4.500]) cylinder(h=6.500, d=3.6);
  translate([197.280,26.500,4.500]) cylinder(h=6.500, d=3.6);
  translate([0,0,3.4]) linear_extrude(1.6) union() {
  translate([3.000,3.000]) difference() { square([22.000,32.000]); translate([0.8,0.8]) square([20.400,30.400]); }
  translate([14.000,19.000]) rotate(90) text("probe 1", size=4.5, font="Liberation Sans:style=Bold", halign="center", valign="center");
  translate([37.000,3.000]) difference() { square([32.890,80.500]); translate([0.8,0.8]) square([31.290,78.900]); }
  translate([53.445,43.250]) rotate(90) text("stick 1", size=4.5, font="Liberation Sans:style=Bold", halign="center", valign="center");
  translate([81.890,3.000]) difference() { square([22.000,32.000]); translate([0.8,0.8]) square([20.400,30.400]); }
  translate([92.890,19.000]) rotate(90) text("probe 2", size=4.5, font="Liberation Sans:style=Bold", halign="center", valign="center");
  translate([115.890,3.000]) difference() { square([32.890,80.500]); translate([0.8,0.8]) square([31.290,78.900]); }
  translate([132.335,43.250]) rotate(90) text("stick 2", size=4.5, font="Liberation Sans:style=Bold", halign="center", valign="center");
  translate([193.780,3.000]) difference() { square([56.000,85.000]); translate([0.8,0.8]) square([54.400,83.400]); }
  translate([221.780,45.500]) rotate(90) text("Pi", size=4.5, font="Liberation Sans:style=Bold", halign="center", valign="center");
}
}
