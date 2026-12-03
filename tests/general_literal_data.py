"""Check that training conversion preserves literals and refuses shell evaluation."""
import importlib.util
import pathlib
import unittest

ROOT = pathlib.Path(__file__).resolve().parent.parent
spec = importlib.util.spec_from_file_location('general_data_builder',ROOT/'tools/make-general-data.py')
builder = importlib.util.module_from_spec(spec)
spec.loader.exec_module(builder)


class LiteralTrainingData(unittest.TestCase):
    def test_literal_arguments(self):
        for source, expected in [
            ('shasum -a 256 "two words.txt"',['shasum','-a','256','two words.txt']),
            ("printf '%s' '$(touch marker)'",['printf','%s','$(touch marker)']),
            ('cp "writer\'s café.txt" "semi;colon.txt"',['cp',"writer's café.txt",'semi;colon.txt']),
            ('printf "%s" ""',['printf','%s','']),
        ]:
            with self.subTest(source=source):
                self.assertEqual(builder.literal_command(source),expected)

    def test_dynamic_or_compound_scripts_remain_scripts(self):
        for source in ['echo "$HOME"','echo `id`','printf a | sort','echo *','echo a; echo b',
                       'NAME=value env','cp a b\nrm c',r'printf "%s" "\$HOME"',
                       'printf a > output','echo {a,b}','echo "unfinished']:
            with self.subTest(source=source):
                self.assertIsNone(builder.literal_command(source))


if __name__ == '__main__':
    unittest.main()
