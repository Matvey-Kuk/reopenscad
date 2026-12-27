Materials

  petg = material("PETG", infill=40, walls=3, layer=0.2);
  part("Arm", print=[90, 0, 0], material=petg) arm();
  $material = petg;                     // for every part without its own; top level

  - A printed material needs `infill` (percent) and `walls` (lines); without them strength is
    unknown. Optional: `layer` 0.2, `line` 0.42 (mm), `top`, `bottom` (layers; left out:
    0.8 mm worth), `pattern` "gyroid", `dry`.
  - Take them from the person's slicer profile. If you guess, say so.
  - `info FILE` shows every number in use, also lines and top and bottom.

Layers
  - A print is weaker pulled apart across its layers than along them: `S_z` against `S`.
  - `print=` of the part gives the direction. No `print=`: layers stack along Z, and the
    report says "layers along Z (no print=)".
  - Same arm, standing on its plate instead of lying on its side:
    $ reopenscad check wall-arm.reopenscad -D 'pose=[0, -90, 0]'
      fail  the arm holds twice the load: safety 1.6 ± 0.2 < 2 (...), between layers at [7.04, -0.32, 17.12]
    against 2.7 ± 0.3, along layers, on its side.

Shell and infill
  Walls, top and bottom are solid; the inside is an even, weaker material by its infill.
  Walls help bending more than infill does. 100 % infill is solid throughout.
  mass("Arm") counts both, without a solve.

Table: MPa, g/cm3. Two numbers are along / across the layers
{TABLE}
  - Middle values of data sheets for solid test bars. Brands differ by 30 % and more.
  - Nylon (PA6, PA12) takes up water from the air and gets much softer: the wet value is
    used unless `dry=true`. Only say dry for a part that stays sealed.
  - TPU: over 5 % stretch there is a warning, over 10 % the answer is unknown.
  - Resins (Formlabs Alpha for Form Studio 1): material("Alpha Grey"), or "Alpha Grey Max Cure".
    Solid, no layers, so no infill= or walls=. Data sheet values; nu, sustained and cyclic
    factors are assumed. They soften early: see max C.
  - Aluminium has no layers: material("AL6061-T6"), judged by its yield strength.

Your own numbers
  material("PETG", infill=40, walls=3, E=1700, S=30, S_z=18)     // replaces those
  material("My resin", E=2200, nu=0.38, S=45, density=1.15)      // a new one: these four
  - With a name from the table, what you leave out stays as in the table (E_z and S_z never
    above E and S; the shear stiffness G_z falls with a lower E and never rises). A new printed name gets E_z = 0.8 E and S_z = 0.5 S.
  - A new name without infill and walls is solid and equally strong in every direction.

Calibrating to real prints
  The print model has not been validated against real prints.
  To replace the table by this printer and this spool (the person does the tests):
  1. Print bars 100 x 12 x 6 mm at 100 % infill, usual temperatures: three lying flat, three
     standing up (100 mm high).
  2. Clamp one end so that L = 80 mm sticks out flat, 6 mm thick. Hang a weight at the tip.
     F = weight_of(kg=...) newtons, b = 12, h = 6, d = how far the tip sinks, mm.
  3. Light weight, bar stays straight again after:  E   = 4 F L^3 / (b h^3 d)    flat bars
                                                    E_z = the same, standing bars
  4. Add weight until it breaks:                    S   = 6 F L / (b h^2)        flat bars
                                                    S_z = the same, standing bars
  5. Take the lowest of the three for S and S_z, the middle one for E and E_z, and write
     them in material(). "Not calibrated" goes away from strength
     with S and S_z, from movements with E and E_z.
  These are short-load numbers; `lasting=` lowers them for longer loads as before.
  Example: 5 N sinks the tip by 2.32 mm: E = 4*5*80^3/(12*6^3*2.32) = 1703 MPa.
