// The plain air cells of one flow step (pull, then the RR3B collision), for
// the Apple GPU. Rust puts the lattice constants in front of this text
// (crates/airflow/src/gpu.rs): P, C0..C2, F0..F2, W, T0..T5, THIRD, LEAST.
// The arithmetic follows crates/airflow/src/collide.rs operation for
// operation, in the same order, so that the bits are the same.
kernel void flow_step(const device float* src [[buffer(0)]],
                      device float* dst [[buffer(1)]],
                      const device uint* kind [[buffer(2)]],
                      device packed_float3* uo [[buffer(3)]],
                      const device packed_float3* force [[buffer(4)]],
                      const device float* mixf [[buffer(5)]],
                      device float* tau_out [[buffer(6)]],
                      constant P& p [[buffer(7)]],
                      uint3 gid [[thread_position_in_grid]]) {
    uint c = (gid.x + 1u) + p.sx * ((gid.y + 1u) + p.sy * (gid.z + 1u));
    if (kind[c] != 0u) return;
    int sx = int(p.sx);
    int sxy = int(p.sx * p.sy);
    float h[19];
    for (int i = 0; i < 19; i++) {
        int off = C0[i] + sx * C1[i] + sxy * C2[i];
        h[i] = src[uint(int(c) - off) * 19u + uint(i)];
    }
    float f0 = p.gx, f1 = p.gy, f2 = p.gz;
    if ((p.flags & 1u) != 0u) {
        float3 pf = float3(force[c]);
        f0 = pf.x + p.gx; f1 = pf.y + p.gy; f2 = pf.z + p.gz;
    }
    float smag = p.smag;
    if ((p.flags & 2u) != 0u) smag = smag * mixf[c];

    float a = h[7] + h[8];
    float b = h[9] + h[10];
    float cc = h[11] + h[12];
    float d = h[13] + h[14];
    float e = h[15] + h[16];
    float g = h[17] + h[18];
    float sxx = h[1] + h[2] + a + b + cc + d;
    float syy = h[3] + h[4] + a + b + e + g;
    float szz = h[5] + h[6] + cc + d + e + g;
    float drho = h[0] + h[1] + h[2] + h[3] + h[4] + h[5] + h[6] + a + b + cc + d + e + g;
    float jx = h[1] - h[2] + h[7] - h[8] + h[9] - h[10] + h[11] - h[12] + h[13] - h[14];
    float jy = h[3] - h[4] + h[7] - h[8] - h[9] + h[10] + h[15] - h[16] + h[17] - h[18];
    float jz = h[5] - h[6] + h[11] - h[12] - h[13] + h[14] + h[15] - h[16] - h[17] + h[18];
    float rho = 1.0f + drho;
    float inv = 1.0f / rho;
    float u0 = (jx + 0.5f * f0) * inv;
    float u1 = (jy + 0.5f * f1) * inv;
    float u2 = (jz + 0.5f * f2) * inv;
    float pr = drho * THIRD;
    float p0 = sxx - pr - rho * u0 * u0;
    float p1 = syy - pr - rho * u1 * u1;
    float p2 = szz - pr - rho * u2 * u2;
    float p3 = a - b - rho * u0 * u1;
    float p4 = cc - d - rho * u0 * u2;
    float p5 = e - g - rho * u1 * u2;

    float tau = p.tau;
    if (smag > 0.0f) {
        float n = sqrt(p0 * p0 + p1 * p1 + p2 * p2 + 2.0f * (p3 * p3 + p4 * p4 + p5 * p5));
        tau = 0.5f * (p.tau + sqrt(p.tau * p.tau + smag * n / rho));
    }
    tau = tau + 0.0f;
    float om = 1.0f / tau;
    float keep = 1.0f - om;
    float gs = 1.0f - 0.5f * om;
    float usq = 1.5f * (u0 * u0 + u1 * u1 + u2 * u2);
    float uf = u0 * f0 + u1 * f1 + u2 * f2;
    float tr = (p0 + p1 + p2) * THIRD;
    p0 = p0 - tr;
    p1 = p1 - tr;
    p2 = p2 - tr;
    float xxy = rho * u0 * u0 * u1 + keep * (2.0f * u0 * p3 + u1 * p0);
    float yzz = rho * u1 * u2 * u2 + keep * (2.0f * u2 * p5 + u1 * p2);
    float xzz = rho * u0 * u2 * u2 + keep * (2.0f * u2 * p4 + u0 * p2);
    float xyy = rho * u0 * u1 * u1 + keep * (2.0f * u1 * p3 + u0 * p1);
    float yyz = rho * u1 * u1 * u2 + keep * (2.0f * u1 * p5 + u2 * p1);
    float xxz = rho * u0 * u0 * u2 + keep * (2.0f * u0 * p4 + u2 * p0);
    float a0 = xxy + yzz, a1 = xzz + xyy, a2 = yyz + xxz, a3 = xxy - yzz, a4 = xzz - xyy, a5 = yyz - xxz;
    uint o = c * 19u;
    for (int i = 0; i < 19; i++) {
        float cx = F0[i], cy = F1[i], cz = F2[i];
        float w = W[i];
        float cu = cx * u0 + cy * u1 + cz * u2;
        float cf = cx * f0 + cy * f1 + cz * f2;
        float eq = drho + rho * (3.0f * cu + 4.5f * cu * cu - usq);
        float ccp = cx * cx * p0 + cy * cy * p1 + cz * cz * p2 + 2.0f * (cx * cy * p3 + cx * cz * p4 + cy * cz * p5);
        float s = 1.5f * cf + gs * (9.0f * cu * cf - 3.0f * uf);
        float v = w * (eq + keep * 4.5f * (ccp - 0.0f) + s);
        v += T0[i] * a0 + T1[i] * a1 + T2[i] * a2 + T3[i] * a3 + T4[i] * a4 + T5[i] * a5;
        // Nothing smaller than STORED_LEAST is kept (lattice.rs).
        if (v < LEAST && v > -LEAST) v = 0.0f;
        dst[o + uint(i)] = v;
    }
    if ((p.flags & 4u) != 0u) uo[c] = packed_float3(u0, u1, u2);
    if ((p.flags & 8u) != 0u) tau_out[c] = tau;
}

// Start check: the single operations of the step on pairs of numbers,
// among them the smallest that 32 bits hold. Six results per pair.
kernel void edge_ops(const device float* a [[buffer(0)]],
                     const device float* b [[buffer(1)]],
                     device float* out [[buffer(2)]],
                     uint gid [[thread_position_in_grid]]) {
    float x = a[gid], y = b[gid];
    uint o = gid * 6u;
    float m = x * y;
    out[o] = m;
    out[o + 1u] = x + y;
    out[o + 2u] = x - y;
    out[o + 3u] = x / y;
    out[o + 4u] = sqrt(fabs(x));
    out[o + 5u] = m + x;
}
