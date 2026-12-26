package com.modrinth.theseus.agent.transformers;

import org.objectweb.asm.Opcodes;
import org.objectweb.asm.tree.ClassNode;
import org.objectweb.asm.tree.FrameNode;
import org.objectweb.asm.tree.InsnList;
import org.objectweb.asm.tree.InsnNode;
import org.objectweb.asm.tree.JumpInsnNode;
import org.objectweb.asm.tree.LabelNode;
import org.objectweb.asm.tree.MethodInsnNode;
import org.objectweb.asm.tree.MethodNode;
import org.objectweb.asm.tree.TypeInsnNode;
import org.objectweb.asm.tree.VarInsnNode;

public final class AuthlibOfflineSkinTransformer extends ClassNodeTransformer {
    private static final String HELPER_INTERNAL = "com/modrinth/theseus/agent/OfflineSkinHelper";

    @Override
    protected boolean transform(ClassNode classNode) {
        boolean modified = false;
        boolean withFrames = needsStackMap(classNode);

        for (final MethodNode method : classNode.methods) {
            if ((method.access & (Opcodes.ACC_ABSTRACT | Opcodes.ACC_NATIVE)) != 0) {
                continue;
            }
            if (method.instructions == null || method.instructions.size() == 0) {
                continue;
            }

            if ((method.name.equals("isAllowedTextureDomain") || method.name.equals("isWhitelistedDomain"))
                    && method.desc.equals("(Ljava/lang/String;)Z")) {
                int argIndex = (method.access & Opcodes.ACC_STATIC) != 0 ? 0 : 1;
                method.instructions.insert(buildDomainWhitelistPrologue(argIndex, withFrames));
                modified = true;
            } else if (method.name.equals("getPackedTextures")
                    && method.desc.equals(
                            "(Lcom/mojang/authlib/GameProfile;)Lcom/mojang/authlib/properties/Property;")) {
                method.instructions.insert(buildObjectReturnPrologue(
                        false,
                        "getOfflinePackedTextures",
                        "(Ljava/lang/Object;)Ljava/lang/Object;",
                        "com/mojang/authlib/properties/Property",
                        "java/lang/Object",
                        withFrames));
                modified = true;
            } else if (method.name.equals("unpackTextures")
                    && method.desc.equals(
                            "(Lcom/mojang/authlib/properties/Property;)Lcom/mojang/authlib/minecraft/MinecraftProfileTextures;")) {
                method.instructions.insert(buildObjectReturnPrologue(
                        false,
                        "unpackOfflineTextures",
                        "(Ljava/lang/Object;)Ljava/lang/Object;",
                        "com/mojang/authlib/minecraft/MinecraftProfileTextures",
                        "java/lang/Object",
                        withFrames));
                modified = true;
            } else if (method.name.equals("getTextures")
                    && method.desc.equals(
                            "(Lcom/mojang/authlib/GameProfile;)Lcom/mojang/authlib/minecraft/MinecraftProfileTextures;")) {
                method.instructions.insert(buildObjectReturnPrologue(
                        false,
                        "getOfflineTexturesModern",
                        "(Ljava/lang/Object;)Ljava/lang/Object;",
                        "com/mojang/authlib/minecraft/MinecraftProfileTextures",
                        "java/lang/Object",
                        withFrames));
                modified = true;
            } else if (method.name.equals("getTextures")
                    && method.desc.equals("(Lcom/mojang/authlib/GameProfile;Z)Ljava/util/Map;")) {
                method.instructions.insert(buildObjectReturnPrologue(
                        false,
                        "getOfflineTexturesLegacy",
                        "(Ljava/lang/Object;)Ljava/util/Map;",
                        "java/util/Map",
                        "java/util/Map",
                        withFrames));
                modified = true;
            } else if (method.name.equals("fetchProfile")
                    && method.desc.equals("(Ljava/util/UUID;Z)Lcom/mojang/authlib/yggdrasil/ProfileResult;")) {
                method.instructions.insert(buildObjectReturnPrologue(
                        true,
                        "fetchOfflineProfileModern",
                        "(Ljava/lang/Object;Ljava/util/UUID;)Ljava/lang/Object;",
                        "com/mojang/authlib/yggdrasil/ProfileResult",
                        "java/lang/Object",
                        withFrames));
                modified = true;
            } else if (method.name.equals("fillProfileProperties")
                    && method.desc.equals("(Lcom/mojang/authlib/GameProfile;Z)Lcom/mojang/authlib/GameProfile;")) {
                method.instructions.insert(buildObjectReturnPrologue(
                        false,
                        "fillOfflineProfileLegacy",
                        "(Ljava/lang/Object;)Ljava/lang/Object;",
                        "com/mojang/authlib/GameProfile",
                        "java/lang/Object",
                        withFrames));
                modified = true;
            }
        }

        return modified;
    }

    private static InsnList buildDomainWhitelistPrologue(int argIndex, boolean withFrames) {
        final LabelNode continueLabel = new LabelNode();
        final InsnList list = new InsnList();
        list.add(new VarInsnNode(Opcodes.ALOAD, argIndex));
        list.add(new MethodInsnNode(
                Opcodes.INVOKESTATIC, HELPER_INTERNAL, "isAllowedOfflineTextureUrl", "(Ljava/lang/String;)Z", false));
        list.add(new JumpInsnNode(Opcodes.IFEQ, continueLabel));
        list.add(new InsnNode(Opcodes.ICONST_1));
        list.add(new InsnNode(Opcodes.IRETURN));
        list.add(continueLabel);
        if (withFrames) {
            list.add(new FrameNode(Opcodes.F_SAME, 0, null, 0, null));
        }
        return list;
    }

    private static InsnList buildObjectReturnPrologue(
            boolean includeSelf,
            String helperMethod,
            String helperDesc,
            String returnInternalName,
            String stackInternalName,
            boolean withFrames) {
        final LabelNode continueLabel = new LabelNode();
        final InsnList list = new InsnList();
        if (includeSelf) {
            list.add(new VarInsnNode(Opcodes.ALOAD, 0));
        }
        list.add(new VarInsnNode(Opcodes.ALOAD, 1));
        list.add(new MethodInsnNode(Opcodes.INVOKESTATIC, HELPER_INTERNAL, helperMethod, helperDesc, false));
        list.add(new InsnNode(Opcodes.DUP));
        list.add(new JumpInsnNode(Opcodes.IFNULL, continueLabel));
        if (!stackInternalName.equals(returnInternalName)) {
            list.add(new TypeInsnNode(Opcodes.CHECKCAST, returnInternalName));
        }
        list.add(new InsnNode(Opcodes.ARETURN));
        list.add(continueLabel);
        if (withFrames) {
            list.add(new FrameNode(Opcodes.F_SAME1, 0, null, 1, new Object[] {stackInternalName}));
        }
        list.add(new InsnNode(Opcodes.POP));
        return list;
    }
}
