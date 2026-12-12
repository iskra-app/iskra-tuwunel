# Layer the pinned upstream binary into the same testee harness used for the fork.
# Load alongside docker/bake.hcl. The upstream OCI revision is the fork point.
variable "upstream_image" {
    default = "ghcr.io/matrix-construct/tuwunel@sha256:907a3c83580c027a8af4b8c205cccea0e5f08a8235a3447fd6a7bebbf3f874ea"
}

target "upstream-binary" {
    matrix = sys
    name = elem("upstream-binary", [sys_name, sys_version, sys_target])
    contexts = {
        runtime = elem("target:base", [sys_name, sys_version, sys_target])
        published = "docker-image://${upstream_image}"
    }
    dockerfile-inline = <<EOF
        FROM runtime
        COPY --from=published /usr/bin/tuwunel /usr/bin/tuwunel
EOF
}

target "complement-upstream" {
    matrix = sys
    name = elem("complement-upstream", [sys_name, sys_version, sys_target])
    tags = [elem_tag("complement-testee", ["release", "published", "native", "upstream", sys_name, sys_version, sys_target], "latest")]
    dockerfile = "${docker_dir}/Dockerfile.complement"
    target = "complement-testee"
    contexts = {
        input = elem("target:upstream-binary", [sys_name, sys_version, sys_target])
        source = elem("target:source", [sys_name, sys_version, sys_target])
        complement-config = elem("target:complement-config", [sys_name, sys_version, sys_target])
    }
    output = ["type=docker"]
}
