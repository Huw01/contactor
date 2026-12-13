import math

G = 9.80665
K = 1.029
GAM = 0.04
M = 1992.0
RHO = 1.225
CDA = 0.57
CF = 391.9
CS = 87.1


def f_aero(va):
    return 0.5 * RHO * CDA * va * abs(va)


def main():
    base = f_aero(12.0)
    assert abs(f_aero(K * 12.0) - (K ** 2) * base) < 1e-9
    assert abs(f_aero(K * 12.0) * (K * 12.0) - (K ** 3) * base * 12.0) < 1e-6
    assert abs(CF + CS - 479.0) < 1e-9
    v1 = 0.04
    v2 = 0.09
    fused = v1 * v2 / (v1 + v2)
    assert fused < min(v1, v2)
    assert abs(v2 / (v1 + v2) + v1 / (v1 + v2) - 1.0) < 1e-12
    me = M * (1.0 + GAM)
    v0 = 10.0
    p = 20000.0
    dt = 1.0
    exact = math.sqrt(v0 * v0 + 2.0 * (p / me) * dt)
    h = 0.25
    n = int(round(dt / h))
    speed = v0
    for _ in range(n):
        def a(vv):
            return (p / max(vv, 1.0)) / me
        k1 = a(speed)
        k2 = a(speed + 0.5 * h * k1)
        k3 = a(speed + 0.5 * h * k2)
        k4 = a(speed + h * k3)
        speed += h / 6.0 * (k1 + 2 * k2 + 2 * k3 + k4)
    assert abs(speed - exact) < 1e-4
    print("parity-ok")


if __name__ == "__main__":
    main()
