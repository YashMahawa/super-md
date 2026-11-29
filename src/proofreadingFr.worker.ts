import aff from "../node_modules/dictionary-fr/index.aff?raw";
import dic from "../node_modules/dictionary-fr/index.dic?raw";
import {runProofreadingWorker} from "./proofreadingWorker";

runProofreadingWorker(aff,dic);
