import java.util.Collections;
import java.util.HashSet;
import java.util.Set;
import org.junit.ComparisonFailure;
import org.junit.runner.Description;
import org.junit.runner.JUnitCore;
import org.junit.runner.notification.Failure;
import org.junit.runner.notification.RunListener;

/** Runs one JUnit class and prints a mark for each test, with what was wanted and got. */
public class Runner extends RunListener {
    private final Set<String> failed = Collections.synchronizedSet(new HashSet<>());

    public static void main(String[] args) throws Exception {
        JUnitCore core = new JUnitCore();
        core.addListener(new Runner());
        boolean good = core.run(Class.forName(args[0])).wasSuccessful();
        System.out.flush();
        Runtime.getRuntime().halt(good ? 0 : 1);
    }

    private static String line(String s) {
        return s == null ? "" : s.replace("\r", "").replace("\n", "\\n");
    }

    @Override
    public void testFailure(Failure failure) {
        String name = failure.getDescription().getMethodName();
        failed.add(name);
        Throwable e = failure.getException();
        String said = line(e.getMessage());
        System.out.println("[fail] " + name);
        if (e instanceof ComparisonFailure) {
            System.out.println("  want: " + line(((ComparisonFailure) e).getExpected()));
            System.out.println("  got: " + line(((ComparisonFailure) e).getActual()));
        } else if (e instanceof AssertionError) {
            int from = said.indexOf("expected:<"), to = said.lastIndexOf("> but was:<");
            if (from >= 0 && to > from) {
                System.out.println("  want: " + said.substring(from + 10, to));
                System.out.println("  got: " + said.substring(to + 11, said.length() - 1));
            } else {
                System.out.println("  " + said);
            }
        } else {
            System.out.println("  crashed: " + e.getClass().getSimpleName() + ": " + said);
            for (StackTraceElement at : e.getStackTrace()) {
                if (at.getClassName().startsWith("java_programs.")) {
                    System.out.println("  at " + at);
                    break;
                }
            }
        }
    }

    @Override
    public void testFinished(Description test) {
        if (!failed.contains(test.getMethodName())) {
            System.out.println("[pass] " + test.getMethodName());
        }
    }
}
