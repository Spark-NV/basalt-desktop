import java.io.PrintWriter;
import java.lang.reflect.InvocationTargetException;
import java.lang.reflect.Method;
import java.lang.reflect.ParameterizedType;
import java.lang.reflect.Type;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Paths;
import java.util.ArrayList;
import java.util.Collection;
import java.util.Deque;
import java.util.LinkedList;
import java.util.List;

class ListNode {
    int val;
    ListNode next;

    ListNode() {}

    ListNode(int val) {
        this.val = val;
    }

    ListNode(int val, ListNode next) {
        this.val = val;
        this.next = next;
    }
}

class TreeNode {
    int val;
    TreeNode left;
    TreeNode right;

    TreeNode() {}

    TreeNode(int val) {
        this.val = val;
    }

    TreeNode(int val, TreeNode left, TreeNode right) {
        this.val = val;
        this.left = left;
        this.right = right;
    }
}

/** Calls a Java solution with each example and writes down what it returns, one line of JSON for each. */
public class Runner {
    private final String text;
    private int at;

    private Runner(String text) {
        this.text = text;
    }

    public static void main(String[] args) throws Exception {
        List<String> lines = Files.readAllLines(Paths.get("input.txt"), StandardCharsets.UTF_8);
        String name = lines.get(0);
        int next = 2;
        try (PrintWriter out = new PrintWriter("results.txt", "UTF-8")) {
            for (int left = Integer.parseInt(lines.get(1)); left > 0; left--) {
                int count = Integer.parseInt(lines.get(next++));
                Method method = find(name, count);
                Object[] given = new Object[count];
                for (int i = 0; i < count; i++) {
                    given[i] = as(new Runner(lines.get(next++)).read(), method.getGenericParameterTypes()[i]);
                }
                StringBuilder said = new StringBuilder();
                try {
                    java.lang.reflect.Constructor<?> make = Solution.class.getDeclaredConstructor();
                    make.setAccessible(true);
                    Object got = method.invoke(make.newInstance(), given);
                    show(said, method.getReturnType() == void.class ? given[0] : got);
                } catch (InvocationTargetException e) {
                    Throwable why = e.getCause();
                    said = new StringBuilder("!" + why.getClass().getSimpleName() + ": " + why.getMessage());
                    for (StackTraceElement line : why.getStackTrace()) {
                        if ("Solution.java".equals(line.getFileName())) {
                            said.append(" (line ").append(line.getLineNumber()).append(")");
                            break;
                        }
                    }
                }
                out.println(said.toString().replace("\n", " "));
                out.flush();
            }
        }
        System.out.flush();
        Runtime.getRuntime().halt(0);
    }

    private static Method find(String name, int count) {
        for (Method m : Solution.class.getDeclaredMethods()) {
            if (m.getName().equals(name) && m.getParameterCount() == count && !m.isSynthetic()) {
                m.setAccessible(true);
                return m;
            }
        }
        System.out.println("Solution.java:1: error: cannot find method " + name + " with " + count + " parameters");
        System.exit(1);
        return null;
    }

    private Object read() {
        char c = text.charAt(at);
        if (c == '[') {
            List<Object> out = new ArrayList<>();
            for (at++; text.charAt(at) != ']'; ) {
                out.add(read());
                if (text.charAt(at) == ',') {
                    at++;
                }
            }
            at++;
            return out;
        }
        if (c == '"') {
            StringBuilder out = new StringBuilder();
            for (at++; text.charAt(at) != '"'; at++) {
                char d = text.charAt(at);
                if (d == '\\') {
                    d = text.charAt(++at);
                    d = d == 'n' ? '\n' : d == 't' ? '\t' : d;
                }
                out.append(d);
            }
            at++;
            return out.toString();
        }
        int from = at;
        while (at < text.length() && ",]".indexOf(text.charAt(at)) < 0) {
            at++;
        }
        String word = text.substring(from, at);
        return word.equals("null") ? null : word.equals("true") ? Boolean.TRUE : word.equals("false") ? Boolean.FALSE
            : (Object) new java.math.BigDecimal(word);
    }

    private static Object as(Object value, Type type) {
        if (type instanceof ParameterizedType) {
            Type inner = ((ParameterizedType) type).getActualTypeArguments()[0];
            List<Object> out = new ArrayList<>();
            for (Object v : (List<?>) value) {
                out.add(as(v, inner));
            }
            return out;
        }
        Class<?> c = (Class<?>) type;
        if (c == ListNode.class) {
            ListNode head = null;
            List<?> values = value == null ? new ArrayList<>() : (List<?>) value;
            for (int i = values.size(); i-- > 0; ) {
                head = new ListNode(((Number) values.get(i)).intValue(), head);
            }
            return head;
        }
        if (c == TreeNode.class) {
            return tree((List<?>) value);
        }
        if (c.isArray()) {
            List<?> values = (List<?>) value;
            Object out = java.lang.reflect.Array.newInstance(c.getComponentType(), values.size());
            for (int i = 0; i < values.size(); i++) {
                java.lang.reflect.Array.set(out, i, as(values.get(i), c.getComponentType()));
            }
            return out;
        }
        if (value instanceof Number) {
            Number n = (Number) value;
            return c == int.class || c == Integer.class ? (Object) n.intValue()
                : c == long.class || c == Long.class ? (Object) n.longValue()
                : c == float.class || c == Float.class ? (Object) n.floatValue() : (Object) n.doubleValue();
        }
        return c == char.class || c == Character.class ? (Object) ((String) value).charAt(0) : value;
    }

    private static TreeNode tree(List<?> values) {
        if (values == null || values.isEmpty()) {
            return null;
        }
        List<TreeNode> nodes = new ArrayList<>();
        for (Object v : values) {
            nodes.add(v == null ? null : new TreeNode(((Number) v).intValue()));
        }
        int next = 1;
        for (TreeNode n : nodes) {
            if (n != null) {
                n.left = next < nodes.size() ? nodes.get(next++) : null;
                n.right = next < nodes.size() ? nodes.get(next++) : null;
            }
        }
        return nodes.get(0);
    }

    private static void show(StringBuilder out, Object value) {
        if (value instanceof String || value instanceof Character) {
            out.append('"');
            for (char c : value.toString().toCharArray()) {
                if (c == '"' || c == '\\') {
                    out.append('\\').append(c);
                } else if (c < 32) {
                    out.append(String.format("\\u%04x", (int) c));
                } else {
                    out.append(c);
                }
            }
            out.append('"');
        } else if (value instanceof ListNode) {
            List<Object> values = new ArrayList<>();
            for (ListNode n = (ListNode) value; n != null && values.size() < 100000; n = n.next) {
                values.add(n.val);
            }
            show(out, values);
        } else if (value instanceof TreeNode) {
            List<Object> values = new ArrayList<>();
            Deque<TreeNode> row = new LinkedList<>();
            row.add((TreeNode) value);
            while (!row.isEmpty()) {
                TreeNode n = row.poll();
                values.add(n == null ? null : n.val);
                if (n != null) {
                    row.add(n.left);
                    row.add(n.right);
                }
            }
            while (values.get(values.size() - 1) == null) {
                values.remove(values.size() - 1);
            }
            show(out, values);
        } else if (value instanceof Collection) {
            String between = "[";
            for (Object v : (Collection<?>) value) {
                out.append(between);
                show(out, v);
                between = ",";
            }
            out.append(between.equals("[") ? "[]" : "]");
        } else if (value != null && value.getClass().isArray()) {
            List<Object> values = new ArrayList<>();
            for (int i = 0; i < java.lang.reflect.Array.getLength(value); i++) {
                values.add(java.lang.reflect.Array.get(value, i));
            }
            show(out, values);
        } else {
            out.append(value);
        }
    }
}
