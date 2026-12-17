import Lake
open Lake DSL

package «contactor-physics»

require mathlib from git
  "https://github.com/leanprover-community/mathlib4" @ "v4.36.0"

@[default_target]
lean_lib ContactorPhysics
