package com.modrinth.theseus.agent;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertNotSame;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertSame;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.modrinth.theseus.agent.transformers.AuthlibOfflineSkinTransformer;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Base64;
import java.util.Collection;
import java.util.Collections;
import java.util.List;
import java.util.Map;
import java.util.UUID;
import org.junit.jupiter.api.AfterEach;
import org.junit.jupiter.api.BeforeEach;
import org.junit.jupiter.api.Test;
import org.objectweb.asm.ClassReader;
import org.objectweb.asm.ClassWriter;
import org.objectweb.asm.Label;
import org.objectweb.asm.MethodVisitor;
import org.objectweb.asm.Opcodes;

public class OfflineSkinAgentTest {
    private static final UUID TARGET_UUID = UUID.fromString("5627dd98-e6be-3c21-b8a8-e92344183641");
    private static final UUID OTHER_UUID = UUID.fromString("b50ad385-829d-3141-a216-7e7d7539ba7f");
    private static final String TARGET_NAME = "Cookieee";
    private static final String SKIN_URL =
            "http://127.0.0.1:54321/textures/" + "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef.png";

    @BeforeEach
    void setProps() {
        System.setProperty(OfflineSkinHelper.PROP_UUID, TARGET_UUID.toString());
        System.setProperty(OfflineSkinHelper.PROP_NAME, TARGET_NAME);
        System.setProperty(OfflineSkinHelper.PROP_URL, SKIN_URL);
        System.setProperty(OfflineSkinHelper.PROP_MODEL, "slim");
    }

    @AfterEach
    void clearProps() {
        System.clearProperty(OfflineSkinHelper.PROP_UUID);
        System.clearProperty(OfflineSkinHelper.PROP_NAME);
        System.clearProperty(OfflineSkinHelper.PROP_URL);
        System.clearProperty(OfflineSkinHelper.PROP_MODEL);
    }

    @Test
    void domainWhitelistAllowsOnlyExactConfiguredUrl() {
        assertTrue(OfflineSkinHelper.isAllowedOfflineTextureUrl(SKIN_URL));
        assertFalse(OfflineSkinHelper.isAllowedOfflineTextureUrl("http://127.0.0.1:54321/textures/other.png"));
        assertFalse(OfflineSkinHelper.isAllowedOfflineTextureUrl("https://evil.example/skin.png"));
        assertFalse(OfflineSkinHelper.isAllowedOfflineTextureUrl(null));

        System.clearProperty(OfflineSkinHelper.PROP_URL);
        assertFalse(OfflineSkinHelper.isAllowedOfflineTextureUrl(SKIN_URL));
    }

    @Test
    void transformsAndVerifiesLegacyAuthlib() throws Exception {
        AuthlibFixtureLoader loader = new AuthlibFixtureLoader(false);
        Class<?> sessionClass = loader.loadClass("com.mojang.authlib.yggdrasil.YggdrasilMinecraftSessionService");
        Class<?> profileClass = loader.loadClass("com.mojang.authlib.GameProfile");
        Class<?> propertyClass = loader.loadClass("com.mojang.authlib.properties.Property");
        Class<?> textureClass = loader.loadClass("com.mojang.authlib.minecraft.MinecraftProfileTexture");
        Class<?> typeClass = loader.loadClass("com.mojang.authlib.minecraft.MinecraftProfileTexture$Type");

        Object session = sessionClass.getConstructor().newInstance();
        Object targetProfile =
                profileClass.getConstructor(UUID.class, String.class).newInstance(TARGET_UUID, TARGET_NAME);
        Object otherProfile =
                profileClass.getConstructor(UUID.class, String.class).newInstance(OTHER_UUID, "Notch");

        assertTrue((Boolean)
                sessionClass.getMethod("isWhitelistedDomain", String.class).invoke(null, SKIN_URL));
        assertFalse((Boolean)
                sessionClass.getMethod("isWhitelistedDomain", String.class).invoke(null, "https://evil.example/x.png"));

        @SuppressWarnings("unchecked")
        Map<Object, Object> targetTextures = (Map<Object, Object>) sessionClass
                .getMethod("getTextures", profileClass, boolean.class)
                .invoke(session, targetProfile, true);
        Object skinType = findEnum(typeClass, "SKIN");
        Object skinTexture = targetTextures.get(skinType);
        assertNotNull(skinTexture);
        assertEquals(SKIN_URL, textureClass.getMethod("getUrl").invoke(skinTexture));
        assertEquals("slim", textureClass.getMethod("getMetadata", String.class).invoke(skinTexture, "model"));

        @SuppressWarnings("unchecked")
        Map<Object, Object> otherTextures = (Map<Object, Object>) sessionClass
                .getMethod("getTextures", profileClass, boolean.class)
                .invoke(session, otherProfile, true);
        assertTrue(otherTextures.isEmpty());

        Object filled = sessionClass
                .getMethod("fillProfileProperties", profileClass, boolean.class)
                .invoke(session, targetProfile, true);
        Object props = profileClass.getMethod("getProperties").invoke(filled);
        @SuppressWarnings("unchecked")
        Collection<Object> filledTextures = (Collection<Object>)
                props.getClass().getMethod("get", Object.class).invoke(props, "textures");
        assertEquals(1, filledTextures.size());

        Object skinsRestorerProfile =
                profileClass.getConstructor(UUID.class, String.class).newInstance(TARGET_UUID, TARGET_NAME);
        String mojangPayload = Base64.getEncoder()
                .encodeToString("{\"textures\":{\"SKIN\":{\"url\":\"https://textures.minecraft.net/texture/abc\"}}}"
                        .getBytes(StandardCharsets.UTF_8));
        Object externalProp =
                propertyClass.getConstructor(String.class, String.class).newInstance("textures", mojangPayload);
        Object extProps = profileClass.getMethod("getProperties").invoke(skinsRestorerProfile);
        extProps.getClass().getMethod("put", Object.class, Object.class).invoke(extProps, "textures", externalProp);

        @SuppressWarnings("unchecked")
        Map<Object, Object> preserved = (Map<Object, Object>) sessionClass
                .getMethod("getTextures", profileClass, boolean.class)
                .invoke(session, skinsRestorerProfile, true);
        assertTrue(preserved.isEmpty());

        clearProps();
        Object freshTarget =
                profileClass.getConstructor(UUID.class, String.class).newInstance(TARGET_UUID, TARGET_NAME);
        @SuppressWarnings("unchecked")
        Map<Object, Object> onlineBypass = (Map<Object, Object>) sessionClass
                .getMethod("getTextures", profileClass, boolean.class)
                .invoke(session, freshTarget, true);
        assertTrue(onlineBypass.isEmpty());
    }

    @Test
    void transformsAndVerifiesModernAuthlib6AndRecordAuthlib7() throws Exception {
        for (boolean recordStyle : new boolean[] {false, true}) {
            AuthlibFixtureLoader loader = new AuthlibFixtureLoader(recordStyle);
            Class<?> sessionClass = loader.loadClass("com.mojang.authlib.yggdrasil.YggdrasilMinecraftSessionService");
            Class<?> checkerClass = loader.loadClass("com.mojang.authlib.yggdrasil.TextureUrlChecker");
            Class<?> profileClass = loader.loadClass("com.mojang.authlib.GameProfile");
            Class<?> propertyClass = loader.loadClass("com.mojang.authlib.properties.Property");
            Class<?> propertyMapClass = loader.loadClass("com.mojang.authlib.properties.PropertyMap");
            Class<?> texturesClass = loader.loadClass("com.mojang.authlib.minecraft.MinecraftProfileTextures");
            Class<?> textureClass = loader.loadClass("com.mojang.authlib.minecraft.MinecraftProfileTexture");
            Class<?> resultClass = loader.loadClass("com.mojang.authlib.yggdrasil.ProfileResult");

            assertTrue((Boolean) checkerClass
                    .getMethod("isAllowedTextureDomain", String.class)
                    .invoke(null, SKIN_URL));
            assertFalse((Boolean) checkerClass
                    .getMethod("isAllowedTextureDomain", String.class)
                    .invoke(null, "http://127.0.0.1:9999/other.png"));

            Object session = sessionClass.getConstructor().newInstance();
            Object fetched = sessionClass
                    .getMethod("fetchProfile", UUID.class, boolean.class)
                    .invoke(session, TARGET_UUID, true);
            assertNotNull(fetched);
            Object fetchedProfile = resultClass.getMethod("profile").invoke(fetched);
            assertNotNull(fetchedProfile);

            assertNull(sessionClass
                    .getMethod("fetchProfile", UUID.class, boolean.class)
                    .invoke(session, OTHER_UUID, true));

            Object emptyProfile = recordStyle
                    ? profileClass
                            .getConstructor(UUID.class, String.class, propertyMapClass)
                            .newInstance(
                                    TARGET_UUID,
                                    TARGET_NAME,
                                    propertyMapClass.getConstructor().newInstance())
                    : profileClass.getConstructor(UUID.class, String.class).newInstance(TARGET_UUID, TARGET_NAME);

            Object packed =
                    sessionClass.getMethod("getPackedTextures", profileClass).invoke(session, emptyProfile);
            assertNotNull(packed);
            Object unpacked =
                    sessionClass.getMethod("unpackTextures", propertyClass).invoke(session, packed);
            assertNotNull(unpacked);
            Object skin = texturesClass.getMethod("skin").invoke(unpacked);
            assertEquals(SKIN_URL, textureClass.getMethod("getUrl").invoke(skin));
            assertEquals(
                    "slim", textureClass.getMethod("getMetadata", String.class).invoke(skin, "model"));

            Object modernTextures =
                    sessionClass.getMethod("getTextures", profileClass).invoke(session, emptyProfile);
            assertNotNull(modernTextures);
            Object modernSkin = texturesClass.getMethod("skin").invoke(modernTextures);
            assertEquals(SKIN_URL, textureClass.getMethod("getUrl").invoke(modernSkin));

            Object srMap = propertyMapClass.getConstructor().newInstance();
            String srPayload = Base64.getEncoder()
                    .encodeToString("{\"textures\":{\"SKIN\":{\"url\":\"https://textures.minecraft.net/texture/sr\"}}}"
                            .getBytes(StandardCharsets.UTF_8));
            Object srProp =
                    propertyClass.getConstructor(String.class, String.class).newInstance("textures", srPayload);
            srMap.getClass().getMethod("put", Object.class, Object.class).invoke(srMap, "textures", srProp);
            Object srProfile = recordStyle
                    ? profileClass
                            .getConstructor(UUID.class, String.class, propertyMapClass)
                            .newInstance(TARGET_UUID, TARGET_NAME, srMap)
                    : buildLegacyProfileWithProp(profileClass, srProp);

            assertNull(sessionClass.getMethod("getPackedTextures", profileClass).invoke(session, srProfile));
            assertNull(sessionClass.getMethod("unpackTextures", propertyClass).invoke(session, srProp));
            assertNull(sessionClass.getMethod("getTextures", profileClass).invoke(session, srProfile));
        }
    }

    @Test
    void cachesModernTexturesAndRefreshesOnPropertyChange() throws Exception {
        AuthlibFixtureLoader loader = new AuthlibFixtureLoader(true);
        Class<?> sessionClass = loader.loadClass("com.mojang.authlib.yggdrasil.YggdrasilMinecraftSessionService");
        Class<?> profileClass = loader.loadClass("com.mojang.authlib.GameProfile");
        Class<?> propertyMapClass = loader.loadClass("com.mojang.authlib.properties.PropertyMap");
        Class<?> texturesClass = loader.loadClass("com.mojang.authlib.minecraft.MinecraftProfileTextures");
        Class<?> textureClass = loader.loadClass("com.mojang.authlib.minecraft.MinecraftProfileTexture");

        Object session = sessionClass.getConstructor().newInstance();
        Object profile = profileClass
                .getConstructor(UUID.class, String.class, propertyMapClass)
                .newInstance(
                        TARGET_UUID,
                        TARGET_NAME,
                        propertyMapClass.getConstructor().newInstance());

        Object first = sessionClass.getMethod("getTextures", profileClass).invoke(session, profile);
        Object second = sessionClass.getMethod("getTextures", profileClass).invoke(session, profile);
        assertNotNull(first);
        assertSame(first, second);
        Object firstSkin = texturesClass.getMethod("skin").invoke(first);
        assertEquals(SKIN_URL, textureClass.getMethod("getUrl").invoke(firstSkin));
        assertEquals("slim", textureClass.getMethod("getMetadata", String.class).invoke(firstSkin, "model"));

        String updatedUrl = "http://127.0.0.1:54321/textures/updated.png";
        System.setProperty(OfflineSkinHelper.PROP_URL, updatedUrl);
        System.setProperty(OfflineSkinHelper.PROP_MODEL, "default");

        Object third = sessionClass.getMethod("getTextures", profileClass).invoke(session, profile);
        assertNotNull(third);
        assertNotSame(first, third);
        Object thirdSkin = texturesClass.getMethod("skin").invoke(third);
        assertEquals(updatedUrl, textureClass.getMethod("getUrl").invoke(thirdSkin));
        assertNull(textureClass.getMethod("getMetadata", String.class).invoke(thirdSkin, "model"));

        Object fourth = sessionClass.getMethod("getTextures", profileClass).invoke(session, profile);
        assertSame(third, fourth);
    }

    private static Object buildLegacyProfileWithProp(Class<?> profileClass, Object prop) throws Exception {
        Object profile = profileClass.getConstructor(UUID.class, String.class).newInstance(TARGET_UUID, TARGET_NAME);
        Object props = profileClass.getMethod("getProperties").invoke(profile);
        props.getClass().getMethod("put", Object.class, Object.class).invoke(props, "textures", prop);
        return profile;
    }

    private static Object findEnum(Class<?> enumClass, String name) {
        for (Object value : enumClass.getEnumConstants()) {
            if (value instanceof Enum<?> && ((Enum<?>) value).name().equals(name)) {
                return value;
            }
        }
        throw new AssertionError("Missing enum constant " + name);
    }

    private static final class AuthlibFixtureLoader extends ClassLoader {
        private final boolean recordStyle;
        private final AuthlibOfflineSkinTransformer transformer = new AuthlibOfflineSkinTransformer();

        AuthlibFixtureLoader(boolean recordStyle) {
            super(OfflineSkinAgentTest.class.getClassLoader());
            this.recordStyle = recordStyle;
        }

        @Override
        protected Class<?> findClass(String name) throws ClassNotFoundException {
            byte[] raw = generateClass(name);
            if (raw == null) {
                throw new ClassNotFoundException(name);
            }
            if (name.equals("com.mojang.authlib.yggdrasil.YggdrasilMinecraftSessionService")
                    || name.equals("com.mojang.authlib.yggdrasil.TextureUrlChecker")) {
                ClassReader reader = new ClassReader(raw);
                ClassWriter writer = new ClassWriter(reader, ClassWriter.COMPUTE_MAXS);
                assertTrue(transformer.transform(reader, writer), "Expected transformer to modify " + name);
                raw = writer.toByteArray();
            }
            return defineClass(name, raw, 0, raw.length);
        }

        private byte[] generateClass(String name) {
            switch (name) {
                case "com.mojang.authlib.SignatureState":
                    return buildEnum("com/mojang/authlib/SignatureState", "UNSIGNED", "INVALID", "SIGNED");
                case "com.mojang.authlib.minecraft.MinecraftProfileTexture$Type":
                    return buildEnum(
                            "com/mojang/authlib/minecraft/MinecraftProfileTexture$Type", "SKIN", "CAPE", "ELYTRA");
                case "com.mojang.authlib.properties.Property":
                    return buildPropertyClass(recordStyle);
                case "com.mojang.authlib.properties.PropertyMap":
                    return buildPropertyMapClass();
                case "com.mojang.authlib.GameProfile":
                    return buildGameProfileClass(recordStyle);
                case "com.mojang.authlib.minecraft.MinecraftProfileTexture":
                    return buildProfileTextureClass();
                case "com.mojang.authlib.minecraft.MinecraftProfileTextures":
                    return buildProfileTexturesClass();
                case "com.mojang.authlib.yggdrasil.ProfileResult":
                    return buildProfileResultClass();
                case "com.mojang.authlib.yggdrasil.TextureUrlChecker":
                    return buildTextureUrlCheckerClass();
                case "com.mojang.authlib.yggdrasil.YggdrasilMinecraftSessionService":
                    return buildSessionServiceClass();
                default:
                    return null;
            }
        }
    }

    private static byte[] buildEnum(String internalName, String... constants) {
        ClassWriter cw = new ClassWriter(ClassWriter.COMPUTE_FRAMES | ClassWriter.COMPUTE_MAXS);
        String desc = "L" + internalName + ";";
        cw.visit(
                Opcodes.V1_8,
                Opcodes.ACC_PUBLIC | Opcodes.ACC_FINAL | Opcodes.ACC_SUPER | Opcodes.ACC_ENUM,
                internalName,
                "Ljava/lang/Enum<" + desc + ">;",
                "java/lang/Enum",
                null);
        for (String c : constants) {
            cw.visitField(
                            Opcodes.ACC_PUBLIC | Opcodes.ACC_STATIC | Opcodes.ACC_FINAL | Opcodes.ACC_ENUM,
                            c,
                            desc,
                            null,
                            null)
                    .visitEnd();
        }
        cw.visitField(
                        Opcodes.ACC_PRIVATE | Opcodes.ACC_STATIC | Opcodes.ACC_FINAL | Opcodes.ACC_SYNTHETIC,
                        "$VALUES",
                        "[" + desc,
                        null,
                        null)
                .visitEnd();
        MethodVisitor init = cw.visitMethod(Opcodes.ACC_PRIVATE, "<init>", "(Ljava/lang/String;I)V", null, null);
        init.visitCode();
        init.visitVarInsn(Opcodes.ALOAD, 0);
        init.visitVarInsn(Opcodes.ALOAD, 1);
        init.visitVarInsn(Opcodes.ILOAD, 2);
        init.visitMethodInsn(Opcodes.INVOKESPECIAL, "java/lang/Enum", "<init>", "(Ljava/lang/String;I)V", false);
        init.visitInsn(Opcodes.RETURN);
        init.visitMaxs(0, 0);
        init.visitEnd();

        MethodVisitor values =
                cw.visitMethod(Opcodes.ACC_PUBLIC | Opcodes.ACC_STATIC, "values", "()[" + desc, null, null);
        values.visitCode();
        values.visitFieldInsn(Opcodes.GETSTATIC, internalName, "$VALUES", "[" + desc);
        values.visitMethodInsn(Opcodes.INVOKEVIRTUAL, "[" + desc, "clone", "()Ljava/lang/Object;", false);
        values.visitTypeInsn(Opcodes.CHECKCAST, "[" + desc);
        values.visitInsn(Opcodes.ARETURN);
        values.visitMaxs(0, 0);
        values.visitEnd();

        MethodVisitor clinit = cw.visitMethod(Opcodes.ACC_STATIC, "<clinit>", "()V", null, null);
        clinit.visitCode();
        for (int i = 0; i < constants.length; i++) {
            clinit.visitTypeInsn(Opcodes.NEW, internalName);
            clinit.visitInsn(Opcodes.DUP);
            clinit.visitLdcInsn(constants[i]);
            clinit.visitIntInsn(Opcodes.BIPUSH, i);
            clinit.visitMethodInsn(Opcodes.INVOKESPECIAL, internalName, "<init>", "(Ljava/lang/String;I)V", false);
            clinit.visitFieldInsn(Opcodes.PUTSTATIC, internalName, constants[i], desc);
        }
        clinit.visitIntInsn(Opcodes.BIPUSH, constants.length);
        clinit.visitTypeInsn(Opcodes.ANEWARRAY, internalName);
        for (int i = 0; i < constants.length; i++) {
            clinit.visitInsn(Opcodes.DUP);
            clinit.visitIntInsn(Opcodes.BIPUSH, i);
            clinit.visitFieldInsn(Opcodes.GETSTATIC, internalName, constants[i], desc);
            clinit.visitInsn(Opcodes.AASTORE);
        }
        clinit.visitFieldInsn(Opcodes.PUTSTATIC, internalName, "$VALUES", "[" + desc);
        clinit.visitInsn(Opcodes.RETURN);
        clinit.visitMaxs(0, 0);
        clinit.visitEnd();
        cw.visitEnd();
        return cw.toByteArray();
    }

    private static byte[] buildPropertyClass(boolean recordStyle) {
        ClassWriter cw = new ClassWriter(ClassWriter.COMPUTE_FRAMES | ClassWriter.COMPUTE_MAXS);
        String name = "com/mojang/authlib/properties/Property";
        cw.visit(Opcodes.V1_8, Opcodes.ACC_PUBLIC | Opcodes.ACC_SUPER, name, null, "java/lang/Object", null);
        cw.visitField(Opcodes.ACC_PRIVATE | Opcodes.ACC_FINAL, "name", "Ljava/lang/String;", null, null)
                .visitEnd();
        cw.visitField(Opcodes.ACC_PRIVATE | Opcodes.ACC_FINAL, "value", "Ljava/lang/String;", null, null)
                .visitEnd();

        MethodVisitor init =
                cw.visitMethod(Opcodes.ACC_PUBLIC, "<init>", "(Ljava/lang/String;Ljava/lang/String;)V", null, null);
        init.visitCode();
        init.visitVarInsn(Opcodes.ALOAD, 0);
        init.visitMethodInsn(Opcodes.INVOKESPECIAL, "java/lang/Object", "<init>", "()V", false);
        init.visitVarInsn(Opcodes.ALOAD, 0);
        init.visitVarInsn(Opcodes.ALOAD, 1);
        init.visitFieldInsn(Opcodes.PUTFIELD, name, "name", "Ljava/lang/String;");
        init.visitVarInsn(Opcodes.ALOAD, 0);
        init.visitVarInsn(Opcodes.ALOAD, 2);
        init.visitFieldInsn(Opcodes.PUTFIELD, name, "value", "Ljava/lang/String;");
        init.visitInsn(Opcodes.RETURN);
        init.visitMaxs(0, 0);
        init.visitEnd();

        emitGetter(cw, name, recordStyle ? "name" : "getName", "name", "Ljava/lang/String;");
        emitGetter(cw, name, recordStyle ? "value" : "getValue", "value", "Ljava/lang/String;");
        cw.visitEnd();
        return cw.toByteArray();
    }

    private static byte[] buildPropertyMapClass() {
        ClassWriter cw = new ClassWriter(ClassWriter.COMPUTE_FRAMES | ClassWriter.COMPUTE_MAXS);
        String name = "com/mojang/authlib/properties/PropertyMap";
        cw.visit(Opcodes.V1_8, Opcodes.ACC_PUBLIC | Opcodes.ACC_SUPER, name, null, "java/lang/Object", null);
        cw.visitField(Opcodes.ACC_PRIVATE | Opcodes.ACC_FINAL, "entries", "Ljava/util/Map;", null, null)
                .visitEnd();

        MethodVisitor init = cw.visitMethod(Opcodes.ACC_PUBLIC, "<init>", "()V", null, null);
        init.visitCode();
        init.visitVarInsn(Opcodes.ALOAD, 0);
        init.visitMethodInsn(Opcodes.INVOKESPECIAL, "java/lang/Object", "<init>", "()V", false);
        init.visitVarInsn(Opcodes.ALOAD, 0);
        init.visitTypeInsn(Opcodes.NEW, "java/util/HashMap");
        init.visitInsn(Opcodes.DUP);
        init.visitMethodInsn(Opcodes.INVOKESPECIAL, "java/util/HashMap", "<init>", "()V", false);
        init.visitFieldInsn(Opcodes.PUTFIELD, name, "entries", "Ljava/util/Map;");
        init.visitInsn(Opcodes.RETURN);
        init.visitMaxs(0, 0);
        init.visitEnd();

        MethodVisitor put =
                cw.visitMethod(Opcodes.ACC_PUBLIC, "put", "(Ljava/lang/Object;Ljava/lang/Object;)Z", null, null);
        put.visitCode();
        put.visitVarInsn(Opcodes.ALOAD, 0);
        put.visitFieldInsn(Opcodes.GETFIELD, name, "entries", "Ljava/util/Map;");
        put.visitVarInsn(Opcodes.ALOAD, 1);
        put.visitVarInsn(Opcodes.ALOAD, 2);
        put.visitMethodInsn(
                Opcodes.INVOKESTATIC,
                OfflineSkinAgentTest.class.getName().replace('.', '/'),
                "putMultimapEntry",
                "(Ljava/util/Map;Ljava/lang/Object;Ljava/lang/Object;)Z",
                false);
        put.visitInsn(Opcodes.IRETURN);
        put.visitMaxs(0, 0);
        put.visitEnd();

        MethodVisitor get =
                cw.visitMethod(Opcodes.ACC_PUBLIC, "get", "(Ljava/lang/Object;)Ljava/util/Collection;", null, null);
        get.visitCode();
        get.visitVarInsn(Opcodes.ALOAD, 0);
        get.visitFieldInsn(Opcodes.GETFIELD, name, "entries", "Ljava/util/Map;");
        get.visitVarInsn(Opcodes.ALOAD, 1);
        get.visitMethodInsn(
                Opcodes.INVOKESTATIC,
                OfflineSkinAgentTest.class.getName().replace('.', '/'),
                "getMultimapEntry",
                "(Ljava/util/Map;Ljava/lang/Object;)Ljava/util/Collection;",
                false);
        get.visitInsn(Opcodes.ARETURN);
        get.visitMaxs(0, 0);
        get.visitEnd();

        cw.visitEnd();
        return cw.toByteArray();
    }

    @SuppressWarnings("unchecked")
    public static boolean putMultimapEntry(Map<Object, Object> map, Object key, Object value) {
        List<Object> list = (List<Object>) map.get(key);
        if (list == null) {
            list = new ArrayList<Object>();
            map.put(key, list);
        }
        return list.add(value);
    }

    @SuppressWarnings("unchecked")
    public static Collection<Object> getMultimapEntry(Map<Object, Object> map, Object key) {
        List<Object> list = (List<Object>) map.get(key);
        return list == null ? Collections.emptyList() : list;
    }

    private static byte[] buildGameProfileClass(boolean recordStyle) {
        ClassWriter cw = new ClassWriter(ClassWriter.COMPUTE_FRAMES | ClassWriter.COMPUTE_MAXS);
        String name = "com/mojang/authlib/GameProfile";
        String propMapDesc = "Lcom/mojang/authlib/properties/PropertyMap;";
        cw.visit(Opcodes.V1_8, Opcodes.ACC_PUBLIC | Opcodes.ACC_SUPER, name, null, "java/lang/Object", null);
        cw.visitField(Opcodes.ACC_PRIVATE | Opcodes.ACC_FINAL, "id", "Ljava/util/UUID;", null, null)
                .visitEnd();
        cw.visitField(Opcodes.ACC_PRIVATE | Opcodes.ACC_FINAL, "name", "Ljava/lang/String;", null, null)
                .visitEnd();
        cw.visitField(Opcodes.ACC_PRIVATE | Opcodes.ACC_FINAL, "properties", propMapDesc, null, null)
                .visitEnd();

        if (recordStyle) {
            MethodVisitor init = cw.visitMethod(
                    Opcodes.ACC_PUBLIC,
                    "<init>",
                    "(Ljava/util/UUID;Ljava/lang/String;" + propMapDesc + ")V",
                    null,
                    null);
            init.visitCode();
            init.visitVarInsn(Opcodes.ALOAD, 0);
            init.visitMethodInsn(Opcodes.INVOKESPECIAL, "java/lang/Object", "<init>", "()V", false);
            init.visitVarInsn(Opcodes.ALOAD, 0);
            init.visitVarInsn(Opcodes.ALOAD, 1);
            init.visitFieldInsn(Opcodes.PUTFIELD, name, "id", "Ljava/util/UUID;");
            init.visitVarInsn(Opcodes.ALOAD, 0);
            init.visitVarInsn(Opcodes.ALOAD, 2);
            init.visitFieldInsn(Opcodes.PUTFIELD, name, "name", "Ljava/lang/String;");
            init.visitVarInsn(Opcodes.ALOAD, 0);
            init.visitVarInsn(Opcodes.ALOAD, 3);
            init.visitFieldInsn(Opcodes.PUTFIELD, name, "properties", propMapDesc);
            init.visitInsn(Opcodes.RETURN);
            init.visitMaxs(0, 0);
            init.visitEnd();
            emitGetter(cw, name, "id", "id", "Ljava/util/UUID;");
            emitGetter(cw, name, "name", "name", "Ljava/lang/String;");
            emitGetter(cw, name, "properties", "properties", propMapDesc);
        } else {
            MethodVisitor init =
                    cw.visitMethod(Opcodes.ACC_PUBLIC, "<init>", "(Ljava/util/UUID;Ljava/lang/String;)V", null, null);
            init.visitCode();
            init.visitVarInsn(Opcodes.ALOAD, 0);
            init.visitMethodInsn(Opcodes.INVOKESPECIAL, "java/lang/Object", "<init>", "()V", false);
            init.visitVarInsn(Opcodes.ALOAD, 0);
            init.visitVarInsn(Opcodes.ALOAD, 1);
            init.visitFieldInsn(Opcodes.PUTFIELD, name, "id", "Ljava/util/UUID;");
            init.visitVarInsn(Opcodes.ALOAD, 0);
            init.visitVarInsn(Opcodes.ALOAD, 2);
            init.visitFieldInsn(Opcodes.PUTFIELD, name, "name", "Ljava/lang/String;");
            init.visitVarInsn(Opcodes.ALOAD, 0);
            init.visitTypeInsn(Opcodes.NEW, "com/mojang/authlib/properties/PropertyMap");
            init.visitInsn(Opcodes.DUP);
            init.visitMethodInsn(
                    Opcodes.INVOKESPECIAL, "com/mojang/authlib/properties/PropertyMap", "<init>", "()V", false);
            init.visitFieldInsn(Opcodes.PUTFIELD, name, "properties", propMapDesc);
            init.visitInsn(Opcodes.RETURN);
            init.visitMaxs(0, 0);
            init.visitEnd();
            emitGetter(cw, name, "getId", "id", "Ljava/util/UUID;");
            emitGetter(cw, name, "getName", "name", "Ljava/lang/String;");
            emitGetter(cw, name, "getProperties", "properties", propMapDesc);
        }

        cw.visitEnd();
        return cw.toByteArray();
    }

    private static byte[] buildProfileTextureClass() {
        ClassWriter cw = new ClassWriter(ClassWriter.COMPUTE_FRAMES | ClassWriter.COMPUTE_MAXS);
        String name = "com/mojang/authlib/minecraft/MinecraftProfileTexture";
        cw.visit(Opcodes.V1_8, Opcodes.ACC_PUBLIC | Opcodes.ACC_SUPER, name, null, "java/lang/Object", null);
        cw.visitField(Opcodes.ACC_PRIVATE | Opcodes.ACC_FINAL, "url", "Ljava/lang/String;", null, null)
                .visitEnd();
        cw.visitField(Opcodes.ACC_PRIVATE | Opcodes.ACC_FINAL, "metadata", "Ljava/util/Map;", null, null)
                .visitEnd();

        MethodVisitor init =
                cw.visitMethod(Opcodes.ACC_PUBLIC, "<init>", "(Ljava/lang/String;Ljava/util/Map;)V", null, null);
        init.visitCode();
        init.visitVarInsn(Opcodes.ALOAD, 0);
        init.visitMethodInsn(Opcodes.INVOKESPECIAL, "java/lang/Object", "<init>", "()V", false);
        init.visitVarInsn(Opcodes.ALOAD, 0);
        init.visitVarInsn(Opcodes.ALOAD, 1);
        init.visitFieldInsn(Opcodes.PUTFIELD, name, "url", "Ljava/lang/String;");
        init.visitVarInsn(Opcodes.ALOAD, 0);
        init.visitVarInsn(Opcodes.ALOAD, 2);
        init.visitFieldInsn(Opcodes.PUTFIELD, name, "metadata", "Ljava/util/Map;");
        init.visitInsn(Opcodes.RETURN);
        init.visitMaxs(0, 0);
        init.visitEnd();

        emitGetter(cw, name, "getUrl", "url", "Ljava/lang/String;");

        MethodVisitor getMeta =
                cw.visitMethod(Opcodes.ACC_PUBLIC, "getMetadata", "(Ljava/lang/String;)Ljava/lang/String;", null, null);
        getMeta.visitCode();
        getMeta.visitVarInsn(Opcodes.ALOAD, 0);
        getMeta.visitFieldInsn(Opcodes.GETFIELD, name, "metadata", "Ljava/util/Map;");
        Label nonNull = new Label();
        getMeta.visitJumpInsn(Opcodes.IFNONNULL, nonNull);
        getMeta.visitInsn(Opcodes.ACONST_NULL);
        getMeta.visitInsn(Opcodes.ARETURN);
        getMeta.visitLabel(nonNull);
        getMeta.visitVarInsn(Opcodes.ALOAD, 0);
        getMeta.visitFieldInsn(Opcodes.GETFIELD, name, "metadata", "Ljava/util/Map;");
        getMeta.visitVarInsn(Opcodes.ALOAD, 1);
        getMeta.visitMethodInsn(
                Opcodes.INVOKEINTERFACE, "java/util/Map", "get", "(Ljava/lang/Object;)Ljava/lang/Object;", true);
        getMeta.visitTypeInsn(Opcodes.CHECKCAST, "java/lang/String");
        getMeta.visitInsn(Opcodes.ARETURN);
        getMeta.visitMaxs(0, 0);
        getMeta.visitEnd();

        cw.visitEnd();
        return cw.toByteArray();
    }

    private static byte[] buildProfileTexturesClass() {
        ClassWriter cw = new ClassWriter(ClassWriter.COMPUTE_FRAMES | ClassWriter.COMPUTE_MAXS);
        String name = "com/mojang/authlib/minecraft/MinecraftProfileTextures";
        String texDesc = "Lcom/mojang/authlib/minecraft/MinecraftProfileTexture;";
        String sigDesc = "Lcom/mojang/authlib/SignatureState;";
        cw.visit(Opcodes.V1_8, Opcodes.ACC_PUBLIC | Opcodes.ACC_SUPER, name, null, "java/lang/Object", null);
        cw.visitField(Opcodes.ACC_PRIVATE | Opcodes.ACC_FINAL, "skin", texDesc, null, null)
                .visitEnd();
        cw.visitField(Opcodes.ACC_PRIVATE | Opcodes.ACC_FINAL, "cape", texDesc, null, null)
                .visitEnd();
        cw.visitField(Opcodes.ACC_PRIVATE | Opcodes.ACC_FINAL, "elytra", texDesc, null, null)
                .visitEnd();
        cw.visitField(Opcodes.ACC_PRIVATE | Opcodes.ACC_FINAL, "signatureState", sigDesc, null, null)
                .visitEnd();

        MethodVisitor init = cw.visitMethod(
                Opcodes.ACC_PUBLIC, "<init>", "(" + texDesc + texDesc + texDesc + sigDesc + ")V", null, null);
        init.visitCode();
        init.visitVarInsn(Opcodes.ALOAD, 0);
        init.visitMethodInsn(Opcodes.INVOKESPECIAL, "java/lang/Object", "<init>", "()V", false);
        init.visitVarInsn(Opcodes.ALOAD, 0);
        init.visitVarInsn(Opcodes.ALOAD, 1);
        init.visitFieldInsn(Opcodes.PUTFIELD, name, "skin", texDesc);
        init.visitVarInsn(Opcodes.ALOAD, 0);
        init.visitVarInsn(Opcodes.ALOAD, 2);
        init.visitFieldInsn(Opcodes.PUTFIELD, name, "cape", texDesc);
        init.visitVarInsn(Opcodes.ALOAD, 0);
        init.visitVarInsn(Opcodes.ALOAD, 3);
        init.visitFieldInsn(Opcodes.PUTFIELD, name, "elytra", texDesc);
        init.visitVarInsn(Opcodes.ALOAD, 0);
        init.visitVarInsn(Opcodes.ALOAD, 4);
        init.visitFieldInsn(Opcodes.PUTFIELD, name, "signatureState", sigDesc);
        init.visitInsn(Opcodes.RETURN);
        init.visitMaxs(0, 0);
        init.visitEnd();

        emitGetter(cw, name, "skin", "skin", texDesc);
        emitGetter(cw, name, "signatureState", "signatureState", sigDesc);
        cw.visitEnd();
        return cw.toByteArray();
    }

    private static byte[] buildProfileResultClass() {
        ClassWriter cw = new ClassWriter(ClassWriter.COMPUTE_FRAMES | ClassWriter.COMPUTE_MAXS);
        String name = "com/mojang/authlib/yggdrasil/ProfileResult";
        String gpDesc = "Lcom/mojang/authlib/GameProfile;";
        cw.visit(Opcodes.V1_8, Opcodes.ACC_PUBLIC | Opcodes.ACC_SUPER, name, null, "java/lang/Object", null);
        cw.visitField(Opcodes.ACC_PRIVATE | Opcodes.ACC_FINAL, "profile", gpDesc, null, null)
                .visitEnd();
        cw.visitField(Opcodes.ACC_PRIVATE | Opcodes.ACC_FINAL, "actions", "Ljava/util/Set;", null, null)
                .visitEnd();

        MethodVisitor init =
                cw.visitMethod(Opcodes.ACC_PUBLIC, "<init>", "(" + gpDesc + "Ljava/util/Set;)V", null, null);
        init.visitCode();
        init.visitVarInsn(Opcodes.ALOAD, 0);
        init.visitMethodInsn(Opcodes.INVOKESPECIAL, "java/lang/Object", "<init>", "()V", false);
        init.visitVarInsn(Opcodes.ALOAD, 0);
        init.visitVarInsn(Opcodes.ALOAD, 1);
        init.visitFieldInsn(Opcodes.PUTFIELD, name, "profile", gpDesc);
        init.visitVarInsn(Opcodes.ALOAD, 0);
        init.visitVarInsn(Opcodes.ALOAD, 2);
        init.visitFieldInsn(Opcodes.PUTFIELD, name, "actions", "Ljava/util/Set;");
        init.visitInsn(Opcodes.RETURN);
        init.visitMaxs(0, 0);
        init.visitEnd();

        emitGetter(cw, name, "profile", "profile", gpDesc);
        cw.visitEnd();
        return cw.toByteArray();
    }

    private static byte[] buildTextureUrlCheckerClass() {
        ClassWriter cw = new ClassWriter(ClassWriter.COMPUTE_FRAMES | ClassWriter.COMPUTE_MAXS);
        String name = "com/mojang/authlib/yggdrasil/TextureUrlChecker";
        cw.visit(Opcodes.V1_8, Opcodes.ACC_PUBLIC | Opcodes.ACC_SUPER, name, null, "java/lang/Object", null);
        MethodVisitor m = cw.visitMethod(
                Opcodes.ACC_PUBLIC | Opcodes.ACC_STATIC, "isAllowedTextureDomain", "(Ljava/lang/String;)Z", null, null);
        m.visitCode();
        m.visitInsn(Opcodes.ICONST_0);
        m.visitInsn(Opcodes.IRETURN);
        m.visitMaxs(0, 0);
        m.visitEnd();
        cw.visitEnd();
        return cw.toByteArray();
    }

    private static byte[] buildSessionServiceClass() {
        ClassWriter cw = new ClassWriter(ClassWriter.COMPUTE_FRAMES | ClassWriter.COMPUTE_MAXS);
        String name = "com/mojang/authlib/yggdrasil/YggdrasilMinecraftSessionService";
        cw.visit(Opcodes.V1_8, Opcodes.ACC_PUBLIC | Opcodes.ACC_SUPER, name, null, "java/lang/Object", null);

        MethodVisitor init = cw.visitMethod(Opcodes.ACC_PUBLIC, "<init>", "()V", null, null);
        init.visitCode();
        init.visitVarInsn(Opcodes.ALOAD, 0);
        init.visitMethodInsn(Opcodes.INVOKESPECIAL, "java/lang/Object", "<init>", "()V", false);
        init.visitInsn(Opcodes.RETURN);
        init.visitMaxs(0, 0);
        init.visitEnd();

        MethodVisitor whitelist = cw.visitMethod(
                Opcodes.ACC_PUBLIC | Opcodes.ACC_STATIC, "isWhitelistedDomain", "(Ljava/lang/String;)Z", null, null);
        whitelist.visitCode();
        whitelist.visitInsn(Opcodes.ICONST_0);
        whitelist.visitInsn(Opcodes.IRETURN);
        whitelist.visitMaxs(0, 0);
        whitelist.visitEnd();

        emitNullReturnMethod(
                cw, "getPackedTextures", "(Lcom/mojang/authlib/GameProfile;)Lcom/mojang/authlib/properties/Property;");
        emitNullReturnMethod(
                cw,
                "unpackTextures",
                "(Lcom/mojang/authlib/properties/Property;)Lcom/mojang/authlib/minecraft/MinecraftProfileTextures;");
        emitNullReturnMethod(
                cw,
                "getTextures",
                "(Lcom/mojang/authlib/GameProfile;)Lcom/mojang/authlib/minecraft/MinecraftProfileTextures;");
        emitNullReturnMethod(cw, "fetchProfile", "(Ljava/util/UUID;Z)Lcom/mojang/authlib/yggdrasil/ProfileResult;");

        MethodVisitor legacyTextures = cw.visitMethod(
                Opcodes.ACC_PUBLIC, "getTextures", "(Lcom/mojang/authlib/GameProfile;Z)Ljava/util/Map;", null, null);
        legacyTextures.visitCode();
        legacyTextures.visitMethodInsn(
                Opcodes.INVOKESTATIC, "java/util/Collections", "emptyMap", "()Ljava/util/Map;", false);
        legacyTextures.visitInsn(Opcodes.ARETURN);
        legacyTextures.visitMaxs(0, 0);
        legacyTextures.visitEnd();

        MethodVisitor fill = cw.visitMethod(
                Opcodes.ACC_PUBLIC,
                "fillProfileProperties",
                "(Lcom/mojang/authlib/GameProfile;Z)Lcom/mojang/authlib/GameProfile;",
                null,
                null);
        fill.visitCode();
        fill.visitVarInsn(Opcodes.ALOAD, 1);
        fill.visitInsn(Opcodes.ARETURN);
        fill.visitMaxs(0, 0);
        fill.visitEnd();

        cw.visitEnd();
        return cw.toByteArray();
    }

    private static void emitGetter(ClassWriter cw, String owner, String methodName, String fieldName, String desc) {
        MethodVisitor mv = cw.visitMethod(Opcodes.ACC_PUBLIC, methodName, "()" + desc, null, null);
        mv.visitCode();
        mv.visitVarInsn(Opcodes.ALOAD, 0);
        mv.visitFieldInsn(Opcodes.GETFIELD, owner, fieldName, desc);
        mv.visitInsn(Opcodes.ARETURN);
        mv.visitMaxs(0, 0);
        mv.visitEnd();
    }

    private static void emitNullReturnMethod(ClassWriter cw, String name, String desc) {
        MethodVisitor mv = cw.visitMethod(Opcodes.ACC_PUBLIC, name, desc, null, null);
        mv.visitCode();
        mv.visitInsn(Opcodes.ACONST_NULL);
        mv.visitInsn(Opcodes.ARETURN);
        mv.visitMaxs(0, 0);
        mv.visitEnd();
    }
}
