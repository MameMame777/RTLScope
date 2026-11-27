use super::*;

// ------------------------------------------------------- free-standing ---

pub(super) fn port_direction(tree: &SyntaxTree, node: RefNode<'_>) -> Option<PortDir> {
    let direction = unwrap_node!(node, PortDirection)?;
    let text = nav::first_token(direction).and_then(|locate| tree.get_str(&locate))?;
    match text {
        "input" => Some(PortDir::Input),
        "output" => Some(PortDir::Output),
        "inout" => Some(PortDir::Inout),
        _ => None,
    }
}

/// The name of a user-defined type used in a declaration, if there is one.
///
/// Distinguishes `state_e state;` (a named type RTLScope cannot size) from
/// `input clk;` (no type written at all, which legally means a one-bit wire).
pub(super) fn user_type_name(tree: &SyntaxTree, node: RefNode<'_>) -> Option<String> {
    // `defs::mode_t x;` — the package sits beside the name in the type node,
    // and is kept in front of it so elaboration looks the type up by the same
    // spelling a package's typedefs are bound under. The grammar gives a
    // named type in two shapes, and a bare name is a "class type" to it as
    // often as not, so both are read.
    match unwrap_node!(node.clone(), DataTypeType, ClassType) {
        Some(RefNode::DataTypeType(data_type)) => {
            let (scope, identifier, _dimensions) = &data_type.nodes;
            let name = nav::identifier_str(tree, RefNode::TypeIdentifier(identifier))?;
            let package = scope
                .as_ref()
                .and_then(|scope| nav::package_of(tree, RefNode::PackageScopeOrClassScope(scope)));
            return Some(nav::qualified(package.as_deref(), &name));
        }
        Some(RefNode::ClassType(class_type)) => {
            let (identifier, _params, nested) = &class_type.nodes;
            let (scope, name) = &identifier.nodes;
            // `p::c::x` names a class inside a package, which is not a type
            // this sizes; only the plain `p::t` and `t` are read.
            if !nested.is_empty() {
                return None;
            }
            let name = nav::identifier_str(tree, RefNode::ClassIdentifier(name))?;
            let package = scope
                .as_ref()
                .and_then(|scope| nav::package_of(tree, RefNode::PackageScope(scope)));
            return Some(nav::qualified(package.as_deref(), &name));
        }
        _ => {}
    }
    let type_node = unwrap_node!(node, NetTypeIdentifier, TypeIdentifier)?;
    nav::identifier_str(tree, type_node)
}

pub(super) fn net_type_of(tree: &SyntaxTree, node: RefNode<'_>) -> Option<UNetType> {
    let type_node = unwrap_node!(node, IntegerVectorType, IntegerAtomType, NetType)?;
    let text = nav::first_token(type_node).and_then(|locate| tree.get_str(&locate))?;
    match text {
        "logic" => Some(UNetType::Logic),
        "bit" => Some(UNetType::Bit),
        "reg" => Some(UNetType::Reg),
        "wire" => Some(UNetType::Wire),
        "int" | "integer" => Some(UNetType::Integer),
        _ => None,
    }
}

/// Every identifier token declared by a port declaration's name list.
pub(super) fn identifiers_of(node: RefNode<'_>) -> Vec<sv::Locate> {
    let mut out = Vec::new();
    for child in node.into_iter() {
        match child {
            RefNode::PortIdentifier(x) => {
                if let Some(locate) = nav::identifier(RefNode::PortIdentifier(x)) {
                    out.push(locate);
                }
            }
            RefNode::VariableIdentifier(x) => {
                if let Some(locate) = nav::identifier(RefNode::VariableIdentifier(x)) {
                    out.push(locate);
                }
            }
            _ => {}
        }
    }
    out
}

/// The direction an argument of a task or function was declared with.
pub(super) fn tf_port_direction(
    tree: &SyntaxTree,
    direction: &sv::TfPortDirection,
) -> Option<PortDir> {
    let sv::TfPortDirection::PortDirection(direction) = direction else { return None };
    port_direction(tree, RefNode::PortDirection(direction))
}
